# Experimental Cranelift backend

This crate compiles verified, output-free scalar programs for trusted use. The reference interpreter defines the language behavior. Explicit JIT requests return `BackendUnsupported` for unsupported programs. Buffers, output, host operations and recursion are outside the native profile.

The compiler uses one generated function and inlines acyclic guest calls. It carries values and fuel in SSA block parameters, including stack values at joins and loop headers. Each call and return still carries its canonical fuel charge. A call checks the required logical frame depth before entering its callee. Stack growth checks use the original logical depth even where the optimizer removes a value. Each failure reports the canonical source ID, word version, operation span and remaining language fuel.

## Native boundary

- **Inputs and outputs.** The single internal function uses the platform C convention on 64-bit macOS and Linux. It takes three pointers to disjoint, aligned arrays, the language fuel, and the two logical stack limits. Its `u32` status selects success or a defined failure. Integer and Boolean cells use `i64` storage. A two-cell `u64` array receives the remaining fuel and the canonical operation index. Generated accesses use only bounds-checked compile-time offsets into these arrays. Rust validates the input types, returned status, fuel, location and Boolean encodings before exposing typed values.
- **Arithmetic and effects.** Machine division and remainder have control-flow guards for zero and the signed-minimum overflow case. Verified scalar execution cannot perform guest output, invoke host callbacks or access arbitrary addresses. The detached compiled runner starts with an empty effect state.
- **Physical stack.** The backend inlines all admitted guest calls, emits a single native frame and checks for machine call sites and relocations before installation. The measured frame allowance uses Cranelift's stack-pointer-to-frame-pointer offset plus 256 bytes for platform prologue, return address and red-zone overhead. The backend rejects an allowance above 4 KiB. The host must provide a normal stack for the Rust wrapper and generated function. The 64 KiB worker-stack fixture exercises a generated body with 48 live input values.
- **Code allocation and lifetime.** The backend retains at most 64 live module reservations per process and accepts at most 256 KiB of machine code per module. Before lowering, the profile caps expanded operations at 2,048, logical expansion depth at 24, bodies at 256 and virtual stack depth at 64. The finalized code pointer stays private. Its owned module keeps it callable through session changes and frees executable memory when the handle drops. There is no persistent cache.
- **Imports.** Lowering emits no imports. The linker receives a single key with a compiler-selected name and the backend rejects machine calls and relocations. Guest dictionary names are resolved and bound by the verifier before lowering and never enter native symbol lookup.

The Cranelift verifier and this profile check do not establish production security against hostile inputs. The code is owned and mapped using Cranelift's platform facilities.

## Checks

```sh
cargo test --locked --offline -p forthr-cranelift
cargo clippy --locked --offline -p forthr-cranelift --all-targets -- -D warnings
cargo bench --locked --offline -p forthr-cranelift --bench native
```

The integration tests cover signed arithmetic and traps, Boolean encoding, structured branches and loops, bounded acyclic calls, canonical fuel and logical failure order, immutable code ownership, resource caps, and a deterministic independent Rust oracle over 20 generated programs. macOS AArch64 executed these tests. Linux x86-64 running evidence is pending.
