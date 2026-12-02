# Safety and deployment scope

The reference core uses safe Rust and verifies guest types, calls and control-flow joins before execution. The language exposes bounded in-memory output, typed scalar callbacks explicitly registered by the host, and generational buffer handles. The verifier issues executable modules tied to their owning dictionary and host schema. Buffer handles are confined to one isolate. The registry accepts trusted nonblocking callbacks whose cost and result contract the host supplies. Revocation is checked at execution.

The `standard` command runs the native [Forth 2012 profile](FORTH2012.md) for trusted programs. It has conventional byte addresses in a Rust-owned data space, native terminal and filesystem access, and the process's normal authority. The checked dialect's fuel, worker isolation, and replay contract apply to its own entry points.

`standard --jit` adds Cranelift's executable-memory trust boundary. Lowered regions use scratch stack cells and checked guest byte ranges. The wrapper snapshots fixed guest addresses before speculative stores and restores them before an interpreted retry. Code and frame size, compile attempts, execution steps, and the number of cached modules have explicit bounds. Tracing, debugging and configured Forthling limits route through the interpreter. This mode is separate from the verified dialect's Cranelift and Wasmtime profiles.

The Cranelift backend is for trusted scalar programs. Native code generation and executable memory have a separate trust boundary. The backend bounds inlined operations, generated code and physical native stack usage. See [its scoped ABI and ownership design](../crates/ff-cranelift/README.md).

The Wasmtime profile emits and validates its own structured Wasm and uses an allowlist for integer output and checked buffers. It uses no WASI, has an independent engine watchdog, and has fixed guest memory/table and stack limits. The buffer arena belongs to one Wasm invocation and public inputs and outputs are scalar. See [the Wasm profile](../crates/ff-wasm/README.md).

Use the `worker` entry point for the one-shot process profile. The supervisor starts a fixed executable with an empty environment, pipes bounded input/output, applies a wall deadline to the child, and reaps the child when it fails or exceeds the deadline. The deadline starts after the parent has read the bounded request. The guest has no file or network import. Stronger deployment isolation requires OS filesystem and network controls outside this process profile.

| Platform | Observed behavior |
| --- | --- |
| macOS arm64 | Reference, Cranelift, Wasmtime and worker tests executed. Tests observed a CPU hard limit, wall-deadline kill and reap, and output-limit termination. Worker startup applies an eight-second CPU bound. The macOS address-space limit probe was unavailable. |
| Linux x86-64 | Both backends and the worker ran in an amd64 Docker Desktop container. The launcher applies an eight-second CPU limit and a 2 GiB virtual-address-space limit. The Linux probe read the configured soft and hard values from the child process. CI also covers Linux. |
| Other architectures and systems | No supported deployment profile has been verified. |

A snapshot content hash detects inconsistencies. An externally trusted expected hash can check exact bytes against a known artifact. Restore uses the source verifier regardless of hash match. The snapshot envelope excludes live data and compiled native or Wasm artifacts.
