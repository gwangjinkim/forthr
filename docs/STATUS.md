# Implementation status

Implementation branch is `feat/reference-engine`. Bootstrap is `14c5812`, the scalar and immutable dictionary increment is `d483a2d`, the reference engine, optional backends and replay implementation is `d529814`, and the parser-limit fix is `832b6b5`. The three original planning files remain at the repository root. Their operational and semantic contracts remain linked from the living documents.

| Milestone | Implementation and evidence |
| --- | --- |
| M0 | Selected a fresh verified core in [ADR 0015](DECISIONS/0015-verified-core.md). Bootstrapped a Rust 1.99.0 workspace using the proposed MIT or Apache-2.0 choice and provisional crate names. Reproduced exact Forthling and Ferth embedding examples and recorded the release source and artifact hashes. |
| M1 | `2 3 +` yields typed `i64(5)` and costs four fuel units. Tests cover wrapping, operand order, lexical boundaries, division traps, and fuel reserved before logical checks and effects. The scalar suite passed in debug and release. |
| M2 | Explicit signatures, protected caller prefixes, atomic publication, immutable early binding, dictionary inspection and bounded JSON check/run. Opt-in records preserve failed attempts. |
| M3 | Boolean branches, compound loops, bounded guest recursion and source-local failures. Four scripted repairs with frozen evaluator and task hashes exercised partial feedback and runtime failures. Live model feedback benefit remains unmeasured. |
| M4 | Isolate-owned generational buffers, allocation and effect ordering, stale and cross-isolate reference rejection, host schema identity and capability revocation. |
| M5 | Embedding example, interactive REPL, CLI fixtures, Gforth common-subset oracle, and 2,048 bounded deterministic parser and snapshot mutations. [Compatibility](COMPATIBILITY.md) and [deployment scope](SAFETY.md) are documented. |
| M6 | Four reference workloads and independent Rust/Gforth/SBCL results on macOS arm64. The scratch variant that skipped empty fuel checks slowed the measured loops, so the reference keeps its uniform path. [Benchmark results](PERFORMANCE.md). |
| M7 | Optional Cranelift scalar JIT. Acyclic calls, constrained native stack and owned executable memory. Eleven native conformance tests executed on macOS arm64 and Linux x86-64. The tested filter with calls measured 30.9 µs median warm versus 897 µs reference with matching results and fuel. |
| M8 | Validated structured Wasm with bounded integer output and per-invocation managed buffers, pinned Wasmtime, engine watchdog and one-shot worker. Wasm and worker tests exercised language failure, engine watchdog, process deadline, CPU limit, capped output, and reaping. The Linux address-space probe reported 2,147,483,648 for both soft and hard limits. |
| M9 | Full historical dictionary snapshots, source reverification, portable replay in a fresh process, trace truncation, and bounded append-only attempt enrichment and replay. Explicitly scoped to portable local state. The live held-out model comparison remains open. |
| M10–M12 | Evaluated the workload gates. Kept language extensions, numerical/async/parallel integration, LLVM/AOT and ownership changes deferred because the measured workloads establish no requirement for them. [Decision](DECISIONS/0014-later-extensions.md). |
| Forth 2012 profile | Added `forth standard` and `ff_forth2012::session()` with Forthling 0.2.5 and a virtual stack-machine assembler and block editor. The published edition governs this profile. [Profile manual](FORTH2012.md). |

## Forth 2012 verification on 2026-12-02

- The CLI smoke test initially failed on the missing `standard` command. The tools tests initially reported undefined `CODE`, `;CODE`, or `ASSEMBLER`. The final suite exercises those words, file and terminal refill, editor storage, and the failure link for an incomplete assembly definition.
- The macOS arm64 release binary registered all 435 distinct names in the final November 2014 edition. The pinned committee Core, Core Plus, all 12 main-suite groups, separate floating-point suite and Paranoia completed with zero reported errors. The independent Extended-Character suite passed 26 checks.
- The conventional profile ran the existing shared CRC-32, FNV-1a, and binary lower-bound benchmark sources with `--memory 4M`. They returned `2220358034`, `377621026472220549`, and `1216060449` respectively.
- The locked default workspace run passed 90 tests and the all-features run passed 95. Formatting and workspace Clippy passed for both profiles. Physical terminal rendering and additional operating systems remain outside this run's observations. The [conformance runner](../crates/ff-forth2012/conformance/verify.rb) accepts the pinned archives and retains per-phase logs.

### Forth 2012 performance on 2026-12-02

The workspace release profile now uses fat LTO and one codegen unit. The call-heavy filter, FNV-1a, CRC-32, and binary lookup ran 1.81×, 1.81×, 1.47×, and 1.71× faster on macOS arm64 with matching checksums. The optimized release binary passed the conformance runner. The all-features workspace suite passed 95 tests, formatting, and Clippy. See the [comparison report](PERFORMANCE-FORTH2012.md) for baselines, scratch experiments, and reproducible raw samples.

### Forth 2012 Cranelift on 2026-12-02

`forth standard --jit` compiles eligible Forthling regions and preserves interpreter fallback. The first CLI test failed because the option was absent. The finished tests cover counted-loop calls, legacy assembler and synonym behavior, version invalidation, memory rollback, exact steps and depth, and bypass under tracing or limits. The release binary passed the pinned 435-word inventory and Core, main, floating-point and Extended-Character checks with each dispatch mode. The default workspace suite passed 90 tests and the all-features suite passed 101. Four release-specific native tests, formatting, and Clippy passed.

The same release binary measured JIT speedups of 53.7×, 42.3×, 17.0× and 42.0× on the filter, FNV-1a, CRC-32 and binary lookup on macOS arm64. All 282 samples matched expected checksums. [Benchmark report](PERFORMANCE-FORTH2012.md#initial-cranelift-results)

### Forth 2012 bootstrap and native tuning on 2026-12-02

The Rust seed installs 31 words and system slots, then compiles 42 definitions from Forth source before loading host facilities. Twenty former Rust primitives now compile as Forth. The bootstrap tests exercise execution tokens and 57 independent arithmetic cases. The JIT passes comparison predicates directly to native branches, selects the results of bounded pure `IF` branches, and forwards up to four fixed cells through native loops. The differential tests compare native and interpreter results, exact instruction counts and stack limits for both arms, aliasing and partial overlap, and skipped invalid memory access. The tuned release passed the pinned 435-name inventory, Core, main, floating-point and Extended-Character checks with each dispatch mode. [Bootstrap and native execution](FORTH2012.md)

Disassembly showed NEON vectorization in ccforth's filter, branchless bit rounds in its CRC-32, and register forwarding in its lookup. The matched native release rerun measured 1.37×, 2.48× and 1.58× speedups for Rust on those workloads. All 282 samples matched independent checksums, with zero native retries in the timed workload runs. The Rust filter remains scalar and guest lookup still checks dynamic accesses. [Tuned benchmark results](PERFORMANCE-FORTH2012.md#tuned-cranelift-results)

The locked workspace passed 92 default and 106 all-features tests on macOS arm64 with Rust 1.99.0. Formatting, all-feature Clippy with warnings denied, Ruby syntax, and the diff check passed. The current checkout is `feat/reference-engine`. This increment has no additional platform results. The measured filter and lookup gaps remain the next targets for performance work.

### Forth 2012 loop optimization and smaller seed on 2026-12-02

The Cranelift planner matches pure unit countdowns with an invariant threshold and proves a checked memory span for supported binary search loops. The first reducer matcher test failed before implementation. The final regressions compare interpreter and JIT results, steps and peak depth across 80 reduction cases and 105 searches on unsorted data. They also cover transactional retry for wrapped addresses and rejection of memory and loop shapes outside the proofs. The filter fell from 422.7 µs to 0.20 µs per original batch. Lookup fell from 7.246 ms to 2.110 ms. The two tuned workloads finished faster than ccforth in the same run. All 282 samples matched their checksums. [Benchmarks and raw samples](PERFORMANCE-FORTH2012.md#closed-form-filter-and-checked-lookup)

The Rust seed shrank from 31 to 29 entries and now compiles 41 early definitions. Twenty-four more former Rust primitives live in the Forth prelude. `WHILE` and `REPEAT` compose branch words through `POSTPONE`. A control-stack regression caught acceptance of an invalid `WHILE` during development, and the fixed prelude preserves the compiler error. The final release passed the pinned 435-name inventory and Core, main, floating-point and Extended-Character checks with JIT enabled and disabled. On `feat/reference-engine`, formatting, Clippy with warnings denied, and 100 default and 117 all-feature workspace tests passed with Rust 1.99.0 on macOS arm64. The vendored interpreter's 83 unit tests also passed in debug mode.

### PBMC3k cross-engine benchmark on 2026-12-02

The shared Forth filter reads three observed QC metrics for each of 2,700 PBMC3k barcodes. The barcode kernel searches all 2,700 actual keys in shuffled query order. A fresh archive extraction regenerated the original metrics byte for byte. The benchmark smoke run first rejected the expected native names because Cranelift had inlined the kernels into their caller words. The runner now verifies those compiled callers. All 216 final samples matched independent checksums, and both Rust JIT processes reported zero retries. The Rust JIT measured 4.469 µs for the complete QC pass and 58.813 µs for all barcode lookups, versus 2.555 µs and 56.078 µs for ccforth on macOS arm64. [Benchmark results and reproduction](PERFORMANCE-FORTH2012.md#pbmc3k-filter-and-barcode-lookup)

### PBMC3k affine scan tuning on 2026-12-02

The optional JIT proves a checked span for read-only, fixed-stride counted loops and pairs adjacent cell loads. Predicate and small literal multiply lowering shorten the scalar loop. The scan matcher and wrapped-base retry tests first failed on the previous compiler. The final cases cover runtime-edited data, signed wrapping arithmetic, nonzero starts, exact steps and stack depth, unaligned loads and end-of-memory errors. The locked workspace passed 104 default and 124 all-feature tests, formatting and all-feature Clippy. The pinned release inventory, Core, main, floating-point and Extended-Character checks passed with JIT enabled and disabled on macOS arm64.

The matched PBMC3k rerun measured 4.625 to 2.258 µs for the Rust QC pass and 61.258 to 60.836 µs for barcode lookup. The barcode machine code matched byte for byte. All 252 samples matched their independent checksums and both Rust builds recorded zero native retries. ccforth measured 1.672 and 51.977 µs. The older synthetic benchmark runner also verified 282 samples. [Profile and benchmark results](PERFORMANCE-FORTH2012.md#pbmc3k-affine-scan-tuning)

### PBMC3k grouped reads and exact lookup accounting on 2026-12-02

The grouped-scan planner's first test failed before it could prove independent wrapping terms. The implementation now uses four partial sums and pairs contiguous loads across rows. The regression cases cover dependent accumulators, nonzero starts, complete groups, tails, signed wrapping, runtime edits, and exact instruction counts and stack depths. The checked search uses one bounded, immutable rank-accounting table when a literal width matches. Its differential run covers 132 searches, including unsorted data, nonzero starts and unequal branch depths.

The matched real-data comparison improved the Rust QC pass from 2.172 to 1.883 µs and barcode lookup from 59.563 to 49.250 µs. ccforth measured 1.688 and 52.148 µs. All 252 samples matched checksums, with identical projected steps and zero retries for both Rust releases. The locked workspace passed 107 default and 128 all-feature tests, formatting and all-feature Clippy. The pinned 435-name inventory and Core, main, floating-point and Extended-Character suites passed on macOS arm64 with the JIT enabled and disabled. [Profile and benchmark results](PERFORMANCE-FORTH2012.md#pbmc3k-grouped-scans-and-lookup-accounting)

In a second comparison, the optional native batch compiled all 64 passes into one timed Rust region. It measured 1.813 µs for QC and 49.391 µs for lookup, versus 1.773 and 51.750 µs for ccforth. All 252 batch samples matched checksums with zero retries.

### PBMC3k predicate masks on 2026-12-02

The new CLIF test initially saw `Bor` for two proved disjoint predicate bits. The rewrite now selects both bits directly into a full-width cell. The tests verify shifted and reversed bits plus ordinary OR for shared bits and arbitrary cells. This is a local rule in the optional Cranelift backend. The compiled AArch64 four-row loop fell from 69 to 66 instructions.

The matched native-batch QC run measured 1.875 to 1.734 µs for Rust and 1.891 µs for ccforth. Barcode lookup measured 51.484 to 54.563 µs for Rust and 61.406 µs for ccforth. The per-pass comparison and interleaved QC recheck also put the tuned QC median below ccforth. Both full comparisons verified all 504 samples, equal steps within each configuration, and zero native retries. The pinned inventory and Core, main, floating-point and Extended-Character suites passed with JIT enabled and disabled. On macOS arm64, the locked workspace passed 108 default and 129 all-feature tests, formatting, and all-feature Clippy. [Profile and results](PERFORMANCE-FORTH2012.md#pbmc3k-predicate-mask-tuning)

### PBMC68k wide search tuning on 2026-12-02

The first large midpoint table test hit the old 4,096-rank cap. The JIT now stores exact depth and right-turn accounting in one byte per terminal rank through 131,072 ranks. For a guarded literal width it emits the guaranteed probes without a backedge and carries one bit for the extra terminal rank at each level. The differential test covers wide perfect and irregular trees, nonzero starts, unequal branch peaks, and edits to runtime data.

The larger official PBMC input has 68,579 cells. The same Forth kernels verified all 252 full-run checksums, with equal native steps and zero retries in both Rust builds. Rust lookup took 2,406.750 µs before and 1,604.125 µs after per pass, versus 1,676.375 µs for ccforth. A longer QC recheck measured 41.141 µs for Rust and 45.000 µs for ccforth. The locked workspace passed 109 default and 131 all-feature tests, formatting, and all-feature Clippy. The pinned 435-name inventory and Core, main, floating-point, and Extended-Character checks passed with both dispatch modes on macOS arm64. Measurements on other CPU architectures remain open. [Results and reproduction](PERFORMANCE-FORTH2012.md#pbmc68k-filter-and-barcode-lookup)

### Fixed-displacement barcode probes on 2026-12-02

The PBMC68k disassembly showed serial indexed loads with address arithmetic before each pivot. The JIT now carries a pointer that puts the next pivot at a fixed displacement. The 16 guaranteed probes dropped from 121 to 111 AArch64 instructions and the timed barcode region shrank from 996 to 968 bytes. Differential coverage now uses unaligned runtime cells with nonzero initial bounds, edits, and unequal arm stack peaks.

The matched rerun measured 25.594 to 21.695 µs on PBMC3k and 1,596.250 to 1,395.500 µs on PBMC68k. ccforth measured 52.773 and 1,712.625 µs. Both QC passes also ran. All 504 full-run samples matched independent checksums, and the JIT runs had identical native step totals and zero retries. The pinned inventory and Core, main, floating-point, and Extended-Character checks passed in both dispatch modes. Formatting, Clippy, and 109 default and 131 all-feature locked workspace tests passed. The remaining performance question is how much of the query-order effect comes from cache locality versus branch behavior. [Profile and results](PERFORMANCE-FORTH2012.md#fixed-displacement-barcode-probes)

### Overlapped probes for shuffled barcode lookup on 2026-12-02

The Instruments traces exported no hardware events. At 128 KiB, the eight-way LRU model estimated 280,085 misses per shuffled pass and 9,108 per sorted pass. A control that removed the optional branch left the lookup time gap near 0.85 ms. The evidence favors locality, with the elapsed-time split still unmeasured.

The JIT now overlaps both child loads at two levels of wide, guarded literal-width searches. The previous release measured 1,464.250 µs on PBMC68k and the final release measured 1,374.250 µs, versus 1,764.250 µs for ccforth. The timed region grew from 968 to 1,016 bytes. Both QC workloads and both barcode workloads passed all 504 sample checksums, with equal native step totals and zero retries across Rust builds. The pinned Forth 2012 inventory and conformance suites passed in both modes. The default and all-feature workspace runs passed 109 and 131 tests. Formatting and Clippy also passed. A direct hardware counter comparison of the two query orders remains open. [Profile and results](PERFORMANCE-FORTH2012.md#overlapped-probes-for-shuffled-barcode-lookup)

### Paired independent searches on 2026-12-02

The first differential test showed no retry on a partially aliased lookup because the prior JIT ran searches serially. The paired path proves an indexed query load, an invariant table and width, and a pure result suffix. Its guard retries on overlapping guest spans, and the test compares results, final key writes, exact steps, and peak depth across empty, even, odd, and aliased runs.

The matched rerun reduced PBMC3k lookup from 23.016 to 16.711 µs and PBMC68k lookup from 1,368.125 to 1,008.500 µs per pass. ccforth took 51.313 and 1,765.750 µs. Both QC workloads ran, and all 504 samples matched their independent checksums. The JIT builds used the same native steps with zero benchmark retries. The PBMC68k timed region grew from 1,020 to 1,616 bytes, and the release CLI grew by 0.91%. The locked workspace passed 109 default and 132 all-feature tests, formatting, and Clippy. The pinned Forth 2012 inventory and suites passed in both dispatch modes. Performance on other architectures remains unmeasured. [Profile and results](PERFORMANCE-FORTH2012.md#paired-independent-barcode-searches)

### Four independent searches on 2026-12-02

The existing search proof now feeds four lanes. The extended differential test compares counts zero through nine, order-sensitive suffixes, final key writes, exact steps, peak depth, and fallback for a partial-byte alias. Every unused tail lane reads the last valid query and contributes no guest result or steps.

The matched rerun reduced PBMC3k lookup from 17.461 to 14.648 µs and PBMC68k lookup from 1,002.000 to 824.750 µs. ccforth took 59.664 and 1,798.250 µs. Both QC workloads ran. All 504 samples matched their checksums, and the Rust builds recorded identical native steps and zero retries. The selected version adds 15 net Rust lines. The timed PBMC68k region grew from 1,616 to 2,800 bytes, and the release CLI stayed the same size. The pinned Forth 2012 inventory and suites passed in both dispatch modes. The locked workspace passed 109 default and 132 all-feature tests, formatting, and Clippy. Performance on other architectures remains unmeasured. [Results and reproduction](PERFORMANCE-FORTH2012.md#four-independent-barcode-searches)

### Eight independent searches on 2026-12-02

The selected eight-lane JIT shares a probe body across the guaranteed tree levels and reuses the existing span checks, tail handling and rank accounting. The differential test now covers counts zero through 17. Fully unrolled eight lanes ran faster in the pilot and emitted 5,728 bytes for the timed PBMC68k region. The selected loop emitted 2,140 bytes, down from 2,800 for four lanes, and added 160 bytes to the release CLI.

The pooled PBMC3k lookup median fell from 13.258 to 12.539 µs. The first run varied with its QC control, and the full recheck measured 13.219 to 12.453 µs. PBMC68k lookup fell from 755.250 to 672.625 µs, versus 1,679.125 µs for ccforth. Both QC workloads ran and all 756 timed samples matched checksums. The two Rust builds reported identical logical steps and zero retries. The pinned Forth 2012 inventory and suites passed in both dispatch modes. Formatting, Clippy, and 109 default and 132 all-feature workspace tests passed. Performance on other architectures remains unmeasured. [Results and reproduction](PERFORMANCE-FORTH2012.md#eight-searches-with-a-shared-probe-loop)

### Sixteen-lane experiment and Forthr release preparation on 2026-12-03

Sixteen lanes used the shared probe loop and passed differential searches with every tail length up to 33 queries. The full rerun measured 14.781 µs on PBMC3k and 619.875 µs on PBMC68k. Eight lanes measured 12.633 and 675.125 µs. The experiment kept exact steps and zero retries in all benchmark processes. The emitted PBMC68k region grew from 2,140 to 4,152 bytes, and the packed-bounds variant was slower in the pilot. The main build keeps eight lanes. [Results and raw samples](PERFORMANCE-FORTH2012.md#sixteen-versus-eight-independent-searches)

Forthr now exposes the checked engine and conventional Forth through one library package. The bidirectional Rust host example returned 50, and the checked callback example exercised enablement and revocation. The renamed release passed the pinned Forth 2012 inventory and suites in both dispatch modes. The locked workspace passed 109 default tests and 132 all-feature tests, formatting, and all-feature Clippy.

## Verification

Rust 1.99.0 ran the following on macOS arm64.

- `cargo fmt --all -- --check`
- Locked workspace tests with default and combined Wasm/JIT features. The final combined workspace run passed 89 tests. Clippy passed with warnings denied for workspace targets and combined features.
- `cargo test -p forthr-core --release --locked --test scalar` and the separate native release conformance suite.
- External Gforth 0.7.3 on the common scalar fixtures, the embedded data-filter example, and the reference/JIT CLI eval examples.
- The frozen feedback corpus and evaluator passed SHA-256 verification.
- A clean archive of the tracked code passed the default core and CLI test suites and reproduced the embedding and scalar CLI examples.

Linux x86-64 passed the same 89 locked workspace tests with both backend features in the `rust:1.99.0-slim-bookworm` amd64 image under Docker Desktop emulation. Its base image build was identified by digest `sha256:2c3a22f0a5533ea2dd5a16627bc841228151faa2d4de2644ac9987e4a2f1f2fa`. Performance measurements refer to macOS arm64 only.

Representative observed failures before implementation include L001 with execution pending, W001 with definitions unsupported, C001 with control flow unsupported, the CLI protocol and worker fixtures with their prior routes absent, and the native and Wasm scalar conformance cases with unsupported backend results. The final parser-limit regression first reported the caller's uncapped value, then passed with the enforced 128-level ceiling.

## Remaining evidence gates

The live paired model experiment needs a configured inference interface, a fixed settings and cost budget, and a held-out evaluator external to the model. The measured local process profile covers CPU, wall time, input/output and Linux address space. Stronger host filesystem/network isolation and additional deployment platforms have no verification in this ledger.
