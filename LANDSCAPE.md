# Forth in Rust: landscape and product decisions

**Research date: 1 December 2026. Status: planning addendum; no implementation or benchmark result is claimed.**

This document supplements [AGENTS.md](AGENTS.md) and [IMPLEMENTATION_PLAN.md](IMPLEMENTATION_PLAN.md). It records new competitors, narrows the product hypothesis, and brings a small evaluation interface forward. The main plan remains the authority for language semantics, runtime invariants, TDD and Git workflow. Resolve any disagreement explicitly in an architecture decision record.

The research inspected selected primary documentation, Cargo manifests, VM code, sandbox/MCP code and compliance notes. It did **not** build the competitors, execute their test suites, benchmark them, audit security, or search every implementation. Upstream conformance and performance claims remain attributed claims. Moving documentation links must be pinned or version-recorded before source reuse. Missing features below mean they were not established in the reviewed material.

## 1. Name and positioning

FerrumForth was a provisional Rust/iron pun: *ferrum* means iron. It adds no architectural meaning and need not become the public name. Keep the directory `~/projects/rust/forth` while the product is being tested.

`rForth` is short and understandable, but existing projects already use it. These include Rust implementations [ptdecker/rforth](https://github.com/ptdecker/rforth), [4zv4l/rForth](https://github.com/4zv4l/rForth), and [zni/rforth](https://github.com/zni/rforth), plus the non-Rust [RForth](https://github.com/rfo909/RForth). This is a discoverability concern, not a conclusion that the user cannot use that name.

**Forthcell** suggests small computations and isolated execution; **BoundForth** emphasizes bounded resources. Either is a candidate, with no guarantee of repository, package, domain or trademark availability. Avoid names implying formal proof before such evidence exists. Choose the public name after the first useful embedding demo; provisional crate names can remain in the plan until a deliberate rename.

The proposed audience is Rust application developers who want controlled, inspectable customization, including programs produced by coding models. Success means making a concrete workflow easier and more reliable. It does not require replacing every embedded, desktop or native Forth.

## 2. Preserve the original reference set

The new evidence expands the plan; it does not replace the four originally required references or their pinned revisions.

| Original reference | Continuing role |
| --- | --- |
| [rtForth](https://docs.rs/crate/rtforth/0.6.8) | Embedding interfaces, dictionary execution and deterministic mock hosts |
| [Factor](https://docs.factorcode.org/content/article-inference.html) | Stack-effect checking, branch joins, preserved stack prefixes and diagnostics |
| [Gforth](https://gforth.org/) | Primitive contracts, external compatibility fixtures, stack caching and optimization comparisons |
| [ccforth](https://github.com/ncw/ccforth) | Virtual compilation stacks, effects-to-function-signatures, branch merging and compiled/interpreted comparison |

Factor is dynamically typed; its ordinary effect argument names do not constitute the proposed checked `i64`/`bool` types. Ccforth's elimination of stack operations during code generation is already a useful design precedent. The main plan's source register contains exact files and pins. Using every named project means extracting relevant source or design insights with attribution, not linking every runtime into the initial executable.

## 3. Rust implementations worth studying

### Forthling: the closest product baseline

[Forthling's official documentation](https://docs.rs/forthling/latest/forthling/) and [repository](https://github.com/DeSchaker/forthling) describe a broad interpreter with Rust embedding, Python bindings, browser execution and an MCP server. The inspected manifest is version 0.2.5, MIT licensed, with no core dependencies and a Cargo lint forbidding unsafe Rust. It uses `std` and allocated structures; it is not an allocator-free embedded core.

Its [compliance document](https://github.com/DeSchaker/forthling/blob/main/COMPLIANCE.md) describes 64-bit cells, byte-addressed guest memory, compiled instruction sequences and an explicit interpreter. Dictionary/code structures are separate from guest memory. The project reports Forth 2012 word-set coverage and tests; that was not independently certified here.

The existing product already includes JSON, collections, debugging, traces, structured error context and typed Rust host-word registration. Its [sandbox source](https://github.com/DeSchaker/forthling/blob/main/src/sandbox.rs) implements resource limits, permissions and an in-memory filesystem. The [MCP implementation](https://github.com/DeSchaker/forthling/blob/main/mcp/src/lib.rs) keeps definitions between calls and always constructs a sandboxed session. Guests cannot remove its limits or permissions. Ordinary `Forth::new()` has permissive defaults; those are not the MCP defaults.

The useful gap is more precise: the compliance document says wrong argument types are not detected, and stack-effect comments after a colon definition are help text. Typed host registration therefore does not establish guest static typechecking. Bounds-checked linear memory also does not provide per-object lifetime/type guarantees. Browser support compiles the interpreter to Wasm; it is not evidence of guest Forth-to-Wasm code generation.

**Use:** immediate embedding/agent baseline and extension candidate. **Question:** can a checked frontend and restricted host profile supply our desired value without replacing its VM? Do not market sandboxing, MCP or tracing alone as novel.

### Ferth: a compact safe-default core

[Ferth's official documentation](https://docs.rs/ferth/latest/ferth/) and [source](https://github.com/benwebber/ferth) describe a zero-dependency default core, `no_std`, caller-supplied memory, configurable stacks, native-width cells and tail-call optimization. The inspected manifest is version 0.2.0 and MIT licensed. Safe configurations forbid unsafe code; an explicit `unsafe` feature enables unchecked access paths.

Reviewed VM/kernel/data code shows threaded execution, a cached top-of-stack, bounded memory access and an explicit host-builtin yield boundary. Supplied storage can be fixed memory rather than an allocator-backed arena. This is directly useful when designing a small reusable engine. The project claims Forth 2012 support and includes tests/benchmarks; neither conformance nor benchmark results were reproduced here.

Its guest model still uses conventional untyped cells and linear memory. A safe implementation language does not independently prove panic freedom, termination, guest object safety or correct host callbacks. The optional unsafe configuration needs its own assessment.

**Use:** reference for a bounded VM, supplied-memory interfaces and low-overhead interpreter structure. **Question:** would extending this small core be cheaper than building ours while preserving the intended checked semantics?

### Forth3: embedded and asynchronous integration

The standalone [jamesmunns/forth3 repository](https://github.com/jamesmunns/forth3) explicitly says the work moved into [Mnemos's `source/forth3`](https://github.com/tosc-rs/mnemos/tree/main/source/forth3). Its archive status should not be described as abandonment.

The current README describes a Forth-inspired interpreter that requires no allocator and supports native Rust builtins, both blocking and asynchronous. The inspected manifest is version 0.1.0, MIT OR Apache-2.0, with `no_std` configurations and optional standard-library/async features. Reviewed implementation code uses raw pointers, `NonNull` and unsafe blocks internally. It is not an all-safe-Rust implementation simply because its API is Rust.

Its embedded-OS integration is a useful strength: host services and constrained execution are practical concerns rather than only REPL examples. The author's [Mnemos integration article](https://onevariable.com/blog/mnemos-moment-2/) also describes the Bag Of Holding, which exposes Rust objects through type-safe integer object IDs. Host object handles alone are therefore existing practice. Workspace coupling and its particular dialect may add adoption work. The reviewed material does not establish a statically typed guest language or an untrusted-program security boundary.

**Use:** allocator-free design, explicit execution context and asynchronous host integration. Keep Tokio or general async infrastructure out of our first scalar milestone.

### rtForth: embedding precedent, different memory contract

The existing plan pins [rtForth 0.6.8](https://docs.rs/crate/rtforth/0.6.8) at [revision `8f080b7`](https://github.com/chengchangwu/rtforth/tree/8f080b7b04a2649b076b5d57ea239b4604c69ca0). It records MIT OR Apache-2.0 licensing, call threading, embedding examples and mock VM facilities. The README's real-time application emphasis is an architectural intention, not a measured latency guarantee.

The inspected [memory implementation](https://github.com/chengchangwu/rtforth/blob/8f080b7b04a2649b076b5d57ea239b4604c69ca0/src/memory.rs) casts integers to pointers and dereferences them through unsafe code. Its memory and stack-error policies therefore cannot simply become our guest-safety contract. Native host callbacks and a Rust implementation are not sufficient to establish safe execution of arbitrary input.

**Use:** small embedding examples, separation of application services from word execution, and deterministic mock hosts. Keep its original pinned identity in the source ledger even if repository ownership or URLs later change. Do not import historical benchmark tables as current results.

### ptdecker/rforth: small core with honest platform limits

[The README](https://github.com/ptdecker/rforth/blob/main/README.md) describes an early reusable `no_std` core, a `ForthIo` abstraction, allocation-free tokenization, source bootstrapping and a threaded colon compiler. It declares the Unlicense. The inspected Cargo manifest is version 0.9.0, but the README's explicit maturity description is more informative than the version number.

Its test organization includes scripted I/O, tokenizer tests, feature combinations and source fixtures. Unix terminal support uses `libc`; the embedded target is a stub and Windows is unsupported. The traditional flat-memory design and current platform scope do not establish typed guests, a capability sandbox or native compilation.

**Use:** I/O separation, small deterministic tests and transparent platform accounting. It is also a concrete reason why `rforth` would be a crowded public name.

### twolodzko/forth-rs: readable, deliberately partial

[Forth.rs](https://github.com/twolodzko/forth-rs) uses Rust vectors, a hash-map dictionary and expression structures. The reviewed implementation uses `std`, allocation and direct filesystem operations. Its README openly documents departures: signed-only arithmetic, no meaningful cell-size scaling, missing string facilities, and division/remainder behavior that differs from Gforth. It reports passing standard tests for supported features, which is not full standards conformance.

This makes it a useful educational/source reference and a reminder to specify arithmetic before differential testing. It is a weaker foundation for the intended untrusted-guest product. The inspected manifest says version 0.1.0; no explicit license was identified in that manifest or the repository-root listing. Obtain a clear grant before copying or translating source.

**Use:** readable structures and compatibility decision examples. Avoid inferring production readiness from a successful small-program demo.

### Additional reference: rust-embed-forth

[howerj/rust-embed-forth](https://github.com/howerj/rust-embed-forth) is an MIT-licensed Rust version of the `howerj/embed` VM with a precompiled eForth image. Its compact 16-bit dual-stack machine uses shared code/data/stack storage. Source comments explicitly acknowledge that malformed execution can cause panics; the fuller VM specification and image-building tools are in the original project. It is useful for studying boot images and tiny machines, with a different goal from a verified host-embedding interface.

## 4. Fair comparison with C and native systems

Rust alone does not make our engine more useful or faster. Existing systems already cover major parts of the proposed feature list:

| System | Established capability and implication |
| --- | --- |
| [Gforth](https://gforth.org/manual/1.0/Integrating-Gforth.html) | Embeds through `libgforth` and exposes a C API. Its API includes stack pointers and signal-handler interactions; a carefully constrained Rust API could improve a particular integration experience. |
| [Ficl](https://ficl.sourceforge.net/ficl.html) | Designed for embedding, host-code export and wrapping application data. A small embeddable interpreter is an established product category. |
| [pForth](https://github.com/philburk/pforth) | Portable C Forth for 32/64-bit platforms; character I/O can suffice without an OS. A desktop JIT toolchain should not claim a tiny-device footprint advantage without evidence. |
| [VFX Forth](https://www.mpeforth.com/software/pc-systems/vfx-forth-common-features/) | Vendor documents native optimization, inlining, reduced stack traffic and development tools. Native compilation is existing practice; vendor speed claims are not our measurements. |
| [SwiftForth](https://www.forth.com/swiftforth/) | Documents subroutine-threaded native code, inlining, rule-based optimization, source browsing and disassembly. A useful development experience is already part of the competition. |
| [ATLAST](https://www.fourmilab.ch/atlast/atlast2.html) | Documents configurable storage, asynchronous break, and runtime stack/heap/pointer checks. Checked embedding is existing practice in C too. |

Memory-safe Forth also has prior research. Ertl's [2023 Safe Forth paper](https://repositum.tuwien.at/bitstream/20.500.12708/193614/1/Ertl-2023-Memory%20Safety%20Without%20Tagging%20nor%20Static%20Type%20Checking-vor.pdf) proposes separating references from ordinary data; it explicitly describes a paper design at publication. Treat it as conceptual prior art, not evidence of a deployed competitor or a proof for our design.

Statically typed concatenative languages also have prior art, including [Kitten](https://github.com/evincarofautumn/kitten) and [Mirth](https://github.com/mirth-lang/mirth). The proposed advantage must be the useful combination, implementation quality and measured workflow outcome, rather than a claim to have invented types for stack languages.

Measure cold startup, checking/compilation, warm throughput, memory, binary size and host-call costs separately. Match widths, overflow, division, checking and input/output work. Lisp comparisons must distinguish fixed-width arithmetic from arbitrary-precision work. A microbenchmark win cannot establish that an embedding API or model workflow is better.

## 5. The differentiation hypothesis

The promising product is a small checked computation language whose compiler helps both humans and models build valid programs, with explicit host contracts and reproducible execution. This combination needs validation; there is no established “first” or “best” claim.

**Checked guest stacks, values and effects.** Reject wrong operand types, incompatible joins, invalid loop shapes and unavailable host effects before publication. Preserve caller stack prefixes. State exactly which dynamic Forth facilities the checked subset excludes or constrains. Stack/type correctness does not prove that the result meets the user's task.

**Structured partial compiler state.** Expose the current abstract stack, unresolved obligations, expected types, effect requirements and applicable dictionary words at a bounded source position. Distinguish incomplete input from erroneous input. A locally applicable next word is not guaranteed to complete the whole program; diagnostics must not imply that stronger claim. Partial analysis must not execute guest code or publish definitions.

**Precise Rust host contracts.** One registration should describe types, capabilities, errors, bounded work/results and replay identity. Managed handles validate isolate, generation, kind, liveness, permissions and bounds. The runtime cannot make arbitrary Rust callbacks deterministic, cancellable or resource-safe: the application must meet the declared contract.

**Immutable versions and later replay.** Existing callers retain their resolved word identities after redefinition. Record dependencies and host-schema identities; do not confuse a name or coincident numeric ID with semantic identity. Later snapshots/replay preserve those relationships. Checked and tested artifacts are useful, but are not proofs of functional correctness.

**Optional optimized execution.** The reference interpreter defines behavior. An optimized VM or JIT must preserve the specified values, failures, effects, fuel and logical limits. Native compilation is justified by an observed workload and measured benefit. It is not a prerequisite for testing the language's practical value.

## 6. A concrete Rust-host/data-filter pilot

Build one small Rust application that accepts user-defined rules over typed records. Start with deterministic scalar inputs such as `score: i64` and `enabled: bool`; return an acceptance flag or transformed score. Once checked buffers exist, extend to a bounded batch. Keep parsing and large data movement in Rust so the initial question concerns the scripting boundary.

Provide fixed examples for threshold filtering, piecewise transformations and bounded aggregation. Include malformed programs, mismatched types, denied host operations, exhausted fuel and stale handles when those features exist. The host grants only the needed record/buffer access; the guest receives no ambient filesystem, process, network, clock or randomness.

First implement the same externally visible task with forthling and a direct Rust reference. Consider [Rhai's existing safety/embedding model](https://rhai.rs/book/safety/) as a practical non-Forth baseline. Add Ficl through C FFI if the integration comparison justifies the effort. Use Gforth/ccforth for compatible execution comparisons; do not force incompatible semantics into an allegedly identical test.

Evaluate the same model and frozen task set with ordinary diagnostics versus structured compiler feedback. Record success against independent expected outputs, repair attempts, tokens, elapsed time, tool cost and engine resource use. Include failures; distinguish model inference time from VM execution. Use a fixed pilot budget and report setup effort. Postfix notation may help or hinder a model, and neither outcome should be assumed.

The early scalar pilot is deliberately smaller than the eventual data engine. M2/M3 can test feedback and repair; M4/M5 can test useful host-data integration. Do not delay all product evidence until native compilation.

## 7. M0: a bounded build-versus-extend decision

Before committing to a new VM, allocate at most two focused engineering sessions to this decision, with time and outcomes recorded. This is a proposed work budget, not a performance estimate.

1. Pin forthling, ferth and the original reference set; record licenses and the exact inspected files. Reproduce one embedding example for the candidates the environment can run.
2. Write a small table of required guarantees: typed signatures/joins, immutable bindings, managed handles, explicit host effects, bounded execution and structured partial analysis. Classify each as existing, addable through an adapter, requiring a fork, or requiring a different core.
3. Sketch one typed frontend over an existing candidate and one minimal new-core design. Estimate boundary complexity, semantic mismatches, maintenance burden and license obligations; label estimates.
4. Choose extension, fork, or new core in an ADR. Keep the baseline even if choosing a new core. If builds are blocked, record the blocker and provisional decision instead of claiming experimental evidence.

A new core is justified when its contracts cannot be added cleanly and the smaller implementation has a credible verification path. Reuse may instead deliver the user's practical goal sooner. This decision does not reopen every settled detail or require an endless survey. Preserve the original references whichever path is chosen, then proceed to M1's typed `2 3 +` slice with TDD and small Git commits.

## 8. M2/M3: minimal model-facing evidence before JIT

Move only a small, versioned JSON surface forward from the later experimentation work:

| Stage | Deliverable and evidence |
| --- | --- |
| M2 | `check` returns success or bounded diagnostics with stable codes, source spans and expected/actual stack types. `run` uses the same public library semantics and reports the dictionary/host identities and limits used. Failed checks publish nothing. |
| M2 | A host-side append-only attempt recorder retains source/hash, parent attempt, input/context identities, diagnostics, result and actual timing/fuel observations. Mark unavailable telemetry explicitly. |
| M3 | Partial analysis reports branch/loop obligations and applicable words without execution. Add join, recursion/depth and fuel failures to the pilot; measure whether structured feedback improves repairs. |

Use a versioned response schema and explicit incomplete/invalid/verified states. A JSON frontend must not duplicate the checker. Supplying a prior `check` response cannot bypass verification: `run` checks the actual submitted program and current bindings, or accepts only an internally valid verified handle bound to those identities. Neither user-provided hashes nor JSON type claims are trusted certificates.

The controller owns attempt records; guest programs and the coding agent cannot rewrite failed attempts or held-out expectations. Record evaluator/task hashes and distinguish the requested engine from the engine actually used. Keep sensitive host data out by default, bound logs, and store large traces outside Git. Append-only records support traceability but are not automatically tamper-proof or sufficient for complete replay.

**M9 retains full portable snapshots, historical dependency reconstruction, complete replay infrastructure and any training-data/training experiments.** Early records may identify source and dictionary state without claiming a portable snapshot exists. Training stays a separate, conditional experiment after feedback demonstrates value. M6/M7 optimization decisions use the pilot's observed bottlenecks rather than an assumption that execution speed dominates.

## 9. Reuse and implementation discipline

For every copied or translated file, test or code fragment, record repository, exact revision, path, license, destination, reuse mode and retained notices. Translation is adaptation, not an automatic escape from license obligations. A public repository without a clear license is not permission to copy.

The inspected licenses are MIT for forthling, ferth and rust-embed-forth; MIT OR Apache-2.0 for forth3 and rtForth; Unlicense for ptdecker/rforth; and unresolved in the checked twolodzko locations. Recheck the selected revisions and bundled material. Preserve the main plan's Factor BSD notices, ccforth MIT conditions and per-file test review. Keep Gforth GPL core as a design/external execution reference unless a deliberately compatible licensing decision permits incorporation. Commercial product documentation does not grant source redistribution rights.

No new runtime is implemented by this addendum. Once coding starts, each contract becomes meaningful positive, negative and boundary tests through red-green-refactor. Source reading, written plans and upstream test claims must never be reported as our executed verification. Continue only as far as the evidence supports; retain a useful interpreter and revise the product hypothesis when the pilot contradicts it.
