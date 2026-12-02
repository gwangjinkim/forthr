# Wasmtime engine

`ff_wasm::run` takes the read-only projection returned by `Session::wasm_program` after verification and dictionary publication. It emits private WebAssembly, validates it with `wasmparser`, and instantiates it in Wasmtime without WASI. The generated module performs scalar operations in WebAssembly, uses structured control flow for branches and loops, and calls the verified versions of words. Its allowed host imports provide bounded integer output and checked operations on host-managed buffers.

The profile supports `i64`, `bool`, scalar shuffles and arithmetic, structured branches and loops, immutable word calls and bounded recursion. It permits up to 65,536 operand cells, 256 logical call frames, 4,096 reachable bodies, 65,536 canonical operations and 16 MiB of committed output. Inputs must match the verified scalar signature, and the result length and Boolean encodings are checked on return. One fixed-size linear memory holds the operand stack, capped at 512 KiB. The Wasmtime stack is capped at 512 KiB. There are no tables.

Within a single invocation, typed words can allocate, access and free buffers in a fresh host arena. The import checks its operation, argument count, token liveness, index and allocation bounds, and dynamic fuel and quota before committing an effect. The profile caps live object count at 65,536 and live buffer data at 64 MiB. Buffer handles cannot cross the public input/output boundary or persist across invocations. Arbitrary host callbacks are outside this profile.

Canonical block reservations run in the module. The separate Wasmtime instruction watchdog returns `EngineResourceLimit` on exhaustion. Use `run_with_watchdog` to choose an engine budget up to 256 million instructions. Compilation, instantiation and execution happen on every call. Deadline enforcement, process-level limits and deployment containment belong to the separate worker.

Run the engine and reference conformance tests with `cargo test -p forthr-wasm --locked`.
