# AGENTS.md — Rust Forth project operating instructions

## Goal and status

Build a small embeddable typed Forth dialect in Rust through meaningful test-driven development and small Git commits. Use source/design insights from rtForth, Factor, Gforth, and ccforth, and evaluate the newly surveyed Rust implementations before choosing the core. Optional Cranelift and Wasmtime backends follow demonstrated need. Preserve a simple reference interpreter as the behavioral authority.

**Starting point on 1 December 2026:** the plan and competitive review preceded implementation. The [status ledger](docs/STATUS.md) records the implementation and observed evidence. The public name is undecided; `forth` is the working directory. FerrumForth was a placeholder, not a naming decision. Existing `rforth` projects make that name ambiguous. M0 adopted the `ff-*` labels as internal crate names.

The full specification, source review, pinned references, test matrix, Git workflow, and M0–M12 roadmap are in [IMPLEMENTATION_PLAN.md](IMPLEMENTATION_PLAN.md). Read [LANDSCAPE.md](LANDSCAPE.md) for the updated competitors, naming discussion, and product hypothesis. Keep all three files at the repository root. Do not implement a feature from this summary without reading its detailed contract.

**Product hypothesis:** checked guest stack/value types and host effects, structured compiler guidance, and immutable versioned words can make bounded Rust application extensions easier to author, inspect, and reproduce. Rust implementation, safe execution, MCP, persistent dictionaries, and resource limits already exist elsewhere. Measure a useful workflow; do not claim universal superiority or novelty.

## 1. Start and resume

1. Inspect the actual directory, existing instructions, Git root/status, and recent changes. Preserve unrelated user work.
2. On the first implementation session, read the complete plan and landscape once. Begin at M0, including its bounded build-versus-extend decision, then M1 if the environment is ready.
3. On later sessions, read this file, `docs/STATUS.md`, the active milestone, and the relevant specification sections. Resume completed work; do not restart research or scaffolding.
4. Select the smallest observable incomplete behavior whose prerequisites are met. State the expected test and implementation boundary, then proceed.
5. Continue routine reversible work already authorized. Ask only when a material unresolved choice, missing access, or consequential action requires user input.
6. End working increments with evidence and the next task in `docs/STATUS.md`. Distinguish completed work, experiments, and proposals.

User instructions take precedence over this plan. Approved architecture decisions and extracted living specifications may refine it, but record the transfer of authority and resolve contradictions explicitly.

**First useful behavior:** `2 3 +` through the Rust library and CLI, returning typed `[i64(5)]`, with type/arithmetic/fuel boundary tests. Keep heavy backends, numerical libraries, networking, and model APIs out of M1.

## 2. TDD loop

For each behavioral change:

1. **Specify** one observable result, rejection, or resource boundary.
2. **Red:** write and run a meaningful test; observe the intended failure. A dependency/build typo is not sufficient evidence.
3. **Green:** implement the smallest coherent solution; run the focused test.
4. **Refactor** while focused and affected regression tests remain green.
5. **Verify** applicable formatting, lint, build, and regression gates.
6. **Commit** a working increment when local commits are authorized; stage explicit paths and inspect the diff.
7. **Handoff:** record what actually ran, limitations, and the next smallest task.

Do not write tests merely to mirror implementation details or inflate coverage. Prose/rename-only changes do not require behavioral tests. Never weaken expectations, remove limits, disable tests, or edit held-out evaluators to obtain a passing result.

Use positive, negative, and boundary cases for distinct behaviors. Preserve minimized failures from property tests/fuzzing. The implementation under test must not generate its own expected answers without an independent oracle.

## 3. Language invariants

Read plan section 4 for precise grammar and semantics.

- Initial types: `i64`, `bool`, and M4 `buf-i64`. No implicit conversions.
- `: square ( i64 -- i64 ) dup * ;` has a mandatory checked signature. Parenthesized text elsewhere is a comment.
- User signatures are monomorphic initially; built-in shuffles can be polymorphic.
- Every word preserves its untouched caller prefix and cannot consume beyond declared inputs.
- Check full stack types/shapes at joins; equal net depth is insufficient.
- Loop rule: `begin P while B repeat` requires `P: S -> T bool`, `B: T -> S`, and exits with `T`.
- `+`, `-`, `*`, `negate` explicitly wrap at 64 bits. Literal overflow is a compile error. Size/offset arithmetic is checked.
- Division truncates toward zero. Zero divisors and minimum integer divided/remaindered by `-1` produce specified runtime errors.
- Conditions require Boolean values, not integer Forth flags.
- Names are case-sensitive; literal spellings and reserved syntax cannot be definition names.
- Word versions are immutable. Calls bind to the resolved version; redefining a name does not change existing callers.
- Verify a whole submission before atomic dictionary publication. Compile errors preserve prior state.
- Runtime errors clear execution stacks; published definitions and previously committed output/buffer effects remain. Individual primitives obey their atomicity contracts.
- Maintain an explicit compatibility table. Do not claim ANS/Forth 2012 conformance.

## 4. Safety, fuel, and resources

Read plan sections 5–7 before changing runtime, host, or backend boundaries.

- Core parser, checker, IR, reference VM, and managed objects use `#![forbid(unsafe_code)]` in our crate.
- Only the verifier creates verified code. Deserialized data is unverified regardless of claimed types/hashes.
- Bind verified modules to dictionary dependencies and host-schema identities. Coincident numeric IDs across sessions are not interchangeable.
- Guest memory uses opaque checked handles. Validate isolate, slot, generation, kind, liveness, permission, and bounds.
- Handles may alias in the single-threaded first version. Free invalidates all aliases. Retire exhausted generations; never wrap them.
- No guest raw addresses, arbitrary native symbols, FFI, or exposed Rust references. No same-isolate callback re-entry in v0.1.
- Host operations require explicit signatures, capabilities, bounded costs/results, and error contracts. No ambient filesystem/network/process/environment/time/random access.
- Bound compilation inputs/work, stacks, objects/bytes, output, tracing, retained dictionary/code, and snapshots. Fuel is only one limit.
- Guest errors are structured results, not unchecked indexing or panic control flow.
- Generated native code has a separate trust boundary. Rust safety and Cranelift IR validation do not prove emitted machine code safe.
- Hostile-input support requires tested worker/process limits and deployment isolation. A waiting-thread timeout or separate process alone is not a full sandbox.

### Fuel and logical stacks

Use the canonical block-reservation contract in plan section 5.5. Fix costs before optimization. Reserve full block cost on entry; preserve charges through folding/fusion/inlining. Every cycle crosses a positive charge. Variable-work operations validate and reserve work before mutation.

Operand-stack and call-depth limits apply to abstract language execution even when native optimization removes pushes/calls. Preserve their error location and ordering relative to fuel/effects. Bound physical native/Wasm stack usage independently.

Wasmtime fuel is a separate watchdog. Compare successful results, committed effects, semantic error/source location, and language fuel across engines. Do not promise identical physical JIT stacks after errors.

Determinism covers the core and fixed deterministic host implementations/inputs. Record nondeterministic import results for replay or mark the run non-replayable.

## 5. Architecture and dependencies

Start with `ff-core` and `ff-cli`. Add optional backend crates only at their milestones. One verified structured representation governs semantics; the VM executes canonical operations, Cranelift uses its SSA builder, and initial Wasm emission preserves structured control. Do not build a custom register allocator or large optimizer speculatively.

Keep compilation, dictionary publication, and execution distinct. The CLI does not duplicate language semantics. Pin a compatible exact stable Rust toolchain, declare `rust-version`, and commit `Cargo.lock`. Keep heavy/numerical/async dependencies optional.

Shared fixtures may live at workspace root. Executable tests and benchmarks must belong to Cargo packages or explicitly declared targets. Verify discovery; a green workspace command does not prove an unregistered suite ran.

Backend gates:

- **Reference VM:** explicit guest frames; no recursive Rust calls for guest recursion.
- **Optimized VM:** measured hot paths and equivalence of values, traps, effects, fuel, and logical limits.
- **Cranelift:** scalar structured code and acyclic direct calls first; explicit FFI-safe ABI/status paths; owned code lifetime; compiler-owned imports; no guest symbol lookup. Unsupported features fail clearly.
- **Wasm/Wasmtime:** validated modules, allowlisted imports, no ambient WASI, independent host validation, aggregate limits, observed worker/interruption behavior.
- **Snapshots:** preserve the full immutable version graph and latest-name map; remap and reverify historical bindings. Initially exclude live handles/stacks/native code. Embedded hashes do not authenticate authorship.
- **Floats/SIMD/parallelism:** specify numerical/reproducibility behavior first; no implicit fast-math assumptions.

## 6. Source reuse

The plan's sections 2–3 and source register give exact roles, source paths, pins, and licensing observations.

| Project | Role |
| --- | --- |
| rtForth | Embedding/VM interfaces; replace its raw-address memory model |
| Factor | Effect checking, branch/row analysis, diagnostics, later quotations |
| Gforth | Primitive contracts, stack caching, superinstruction insights, external tests/benchmarks |
| ccforth | Virtual compilation stack, call signatures, branch merges, differential fixtures |
| forthling | Closest embedding/agent baseline; inspect existing sandbox, MCP, diagnostics, and host API before reproducing them |
| ferth | Small safe-default VM, caller-supplied memory, `no_std`, and dispatch/host boundary reference |
| forth3 / Mnemos | Allocator-free and asynchronous Rust builtin integration; review its unsafe boundaries |
| ptdecker/rforth | Core/I/O separation, source bootstrap, and deterministic host fixtures |
| twolodzko/forth-rs; rust-embed-forth | Readability, semantic differences, tiny VM/images; clarify missing source permissions before copying |
| Ficl / pForth / VFX / SwiftForth / ATLAST; Rhai | Embedding, tooling, optimized execution, and practical scripting comparisons; not mandatory dependencies |
| Cranelift | Optional native generator |
| Wasmtime/WebAssembly | Optional constrained execution path |
| LLVM | Later AOT experiment after measured need |
| Rayon/Tokio | Optional batch parallelism and orchestration |
| faer/ndarray | Optional numerical/array APIs behind checked host operations |
| Rust/SBCL | Equivalent-semantics performance comparisons; Rust also hosts the engine |

For copied or translated source/tests, record repository, exact commit/version, file, license, reuse mode, destination, and retained notices. Source translations are adaptations, not automatically original code. Do not apply a repository root license to all vendored tests.

Initially use Gforth core as a design/external reference. Incorporating GPL source requires a deliberate compatible licensing choice; do not relabel it permissive. Use each named project where it adds value instead of linking every project from day one.

The landscape survey is not a security audit or benchmark. Pin the exact additional source revisions used at M0 or their integration milestone. In particular, forthling's typed Rust callback API does not statically check guest Forth types; its MCP sandbox already enforces restrictions. Ferth's explicit `unsafe` feature changes its default checking model. Do not misstate either project to manufacture an advantage.

## 7. Milestones

See plan section 10 for each milestone's red tests, implementation tasks, demonstrations, and completion gates.

| Stage | Deliverable | Evidence gate |
| --- | --- | --- |
| M0 | Bounded build-versus-extend decision; minimal workspace, contracts, provenance | Written architecture choice; reproducible build; first behavior ready |
| M1 | Typed scalar library/CLI | Arithmetic/type/fuel boundaries |
| M2 | Definitions, signatures, versions, structured `check`/`run` and partial stack feedback | Prefix/publication/redefinition tests; stable diagnostics and bounded request tests |
| M3 | Branches, loops, bounded VM recursion, early feedback pilot | Join/invariant/cycle/depth tests; immutable evaluator and recorded attempts |
| M4 | Checked buffers/effects | Bounds/staleness/quota/atomicity tests |
| M5 | REPL, embedding, v0.1 | Examples, limits, fuzz targets, platform evidence |
| M6 | Interpreter optimization | Equivalence and measured tradeoffs |
| M7 | Optional Cranelift JIT | Backend/lifetime/resource conformance; cold/warm data |
| M8 | Wasm and constrained workers | Import/limit/interruption tests |
| M9 | Full snapshots, extended protocol, replay/model experiments | Historical bindings, replay, evaluator integrity |
| M10 | Selected language extensions | Concrete task benefit; preserved contracts |
| M11 | Numerical/parallel/async integration | Actual workload; numerical/aliasing/cost tests |
| M12 | LLVM/AOT/ownership experiments | Measured gap and complexity tradeoff |

M8 can proceed from the tested reference core without M7. M9 can begin from M5. A small protocol/feedback experiment starts in M2–M3; full portable snapshots and model integrations stay in M9. Record an early product result before committing substantial effort to M7. Later extensions are conditional research, not prerequisites for a useful engine.

Early compiler feedback reports source spans, stable error codes, expected/actual types, current abstract stack, and locally applicable words for valid prefixes. It must never execute incomplete source or claim that a locally valid next word guarantees a correct completion. Add control-flow obligations in M3 and capability/effect filtering as those contracts become available in M4–M5. Bounded attempt records are append-only experiment evidence; record unavailable snapshot/model fields explicitly rather than inventing them.

## 8. Git and collaboration

- Inspect the Git root before initialization; avoid accidental nested repositories.
- Use small branches and green commits. Include test and implementation together in a coherent final commit; a published red commit is unnecessary.
- Stage explicit paths and review the diff. Preserve unrelated modifications.
- No destructive reset/clean, force-push, shared-history rewrite, invented identity, or automatic publication.
- Commit lockfiles, provenance, small fixtures, minimized failures, and experiment manifests. Exclude secrets, huge traces/corpora, generated binaries, weights, and toolchains.
- Delegate independent review/tests/benchmarks or isolated components. Agree on interfaces/file ownership; use worktrees for concurrent edits.
- One integrator runs the combined affected suites.

## 9. Verification and handoff

After workspace creation, establish:

```bash
cargo fmt --all -- --check
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
```

Use focused tests in the inner loop. Add backend/platform gates when features exist. Expensive fuzzing/benchmarks are targeted checks. Miri does not prove generated JIT code safe. Stop optional verification when the relevant risk/gate is sufficiently addressed.

Report tests actually run and unavailable platforms honestly. Match arithmetic/checking semantics in performance comparisons; record flags, widths, inputs, versions, outputs, and cold/warm costs. Do not compare wrapping integers with arbitrary-precision arithmetic as identical work.

Model experiments retain immutable evaluator/task hashes and failed attempts. The agent cannot edit held-out expectations. Measure task success, tokens, attempts, time, and cost; type-correct output alone is not success.

Maintain `docs/STATUS.md`:

```text
Current milestone:
Last completed behavior:
Commit/branch:
Observed red test and reason:
Green checks actually run:
Checks not run and why:
Source/provenance changes:
Known limitations or regressions:
Next smallest task:
```

## 10. First-session prompt

> Read AGENTS.md, IMPLEMENTATION_PLAN.md, and LANDSCAPE.md, inspect the repository and Git status, and begin at M0. Preserve unrelated work. Complete the bounded build-versus-extend decision, establish the minimal Rust workspace and source/provenance records, then implement M1 with red-green-refactor TDD. Start with `2 3 +` through the public library API, add type/arithmetic/fuel boundary cases, and expose the same behavior through the CLI. Make small local Git commits after working increments. Update docs/STATUS.md with actual test evidence and the next task. Keep optional backends and model APIs out of this first milestone. Continue routine choices already specified; report concrete blockers without inventing successful checks.
