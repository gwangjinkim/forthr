# Forthr

**Embeddable Forth for Rust.** Run Forth 2012 programs, or use a checked Forth dialect for scripts inside your Rust application.

Your Rust application can load Forth source, pass values on the stack, and register Rust functions as Forth words. Use those words to connect scripts to application data and services. The checked profile adds stack signatures, versioned definitions, managed buffers, and an execution budget. Its reference interpreter defines the semantics. The conventional profile provides ordinary Forth facilities for trusted code and can compile eligible regions with Cranelift.

## Try it

Install the `forth` command from GitHub with Cranelift enabled.

```sh
cargo install --git https://github.com/gwangjinkim/forthr.git forthr --locked --features jit
forth eval '2 3 +'
```

From a source checkout, the same examples run through Cargo.

```sh
cargo run --locked -p forthr -- eval --json '2 3 +'
cargo run --locked -p forthr -- eval ': square ( i64 -- i64 ) dup * ; 7 square'
cargo run --locked -p forthr -- repl
cargo run --locked -p forthr-core --example data_filter
```

The first example returns the typed stack `[i64(5)]` and uses four language fuel units. The REPL supports `,words`, `,describe NAME`, `,limits`, `,reset` and `,quit`. Compile failures preserve the prior stack and dictionary. Runtime failures clear the operand stack while preserving definitions and already committed effects.

## Forth 2012

`forth standard` runs conventional programs from files or standard input. The native Rust profile provides the published Core, optional word sets, and their extensions. Use this command for trusted programs that need ordinary Forth facilities such as file access, defining words, or an interactive terminal.

```sh
printf ': SQUARE DUP * ; 7 SQUARE . CR\n' | cargo run --locked -p forthr -- standard
cargo run --locked -p forthr -- standard program.fs
```

Embed it with `forthr::standard::session()`. See the [standard profile manual](docs/FORTH2012.md) for the assembler, block editor, conformance evidence, and reproduction commands.

For call-heavy programs, build with the `jit` feature and run `forth standard --jit`. Eligible words compile on first use. See the [Cranelift benchmark results](docs/PERFORMANCE-FORTH2012.md#closed-form-filter-and-checked-lookup).

## Policy rollout demo

Run two versions of a temperature-alert policy on the same Rust-supplied sensor data. The demo rejects a draft that uses an integer as a branch condition, then compares the old and new rules side by side. It checks capability revocation, frees the reading buffer, and replays the exact result and trace from a dictionary snapshot. Wasmtime checks the full batch and Cranelift checks both scalar rules.

```sh
cargo run --locked -p forthr --features wasm,jit --example policy_rollout
```

## Call Forth from Rust and Rust from Forth

Add Forthr to a Rust project with `cargo add forthr --git https://github.com/gwangjinkim/forthr.git`.

This example registers a Rust function as a Forth word, then calls a Forth definition that uses it. Run it from the checkout with `cargo run --locked -p forthr --example rust_callback`.

```rust
use forthr::standard::{Cell, Throw, session};

fn square(value: Cell) -> Cell {
    value.wrapping_mul(value)
}

fn main() -> Result<(), Throw> {
    let mut forth = session();
    let words = forth.wordlist("FORTH");
    forth.add_word(words, "RUST-SQUARE", |forth| {
        let value = forth.pop()?;
        forth.push(square(value));
        Ok(())
    })?;
    forth.interpret(": APPLY RUST-SQUARE 1+ ;")?;
    forth.push(7);
    forth.interpret("APPLY")?;
    assert_eq!(forth.pop()?, 50);
    Ok(())
}
```

For scripts that need a narrower interface, `forthr::Session` separates checking, publication, and execution. Register a Rust callback using an explicit stack signature, capability, version, and maximum dynamic cost. The [checked callback example](crates/ff-core/examples/data_filter.rs) shows how to enable a capability, run the script, and revoke access. [Language contract](docs/SPEC.md) · [Fuel contract](docs/FUEL.md) · [Trust boundaries](docs/SAFETY.md)

## Benchmarks

Warm median time per complete pass on an Apple M3 Max. Each engine runs the same Forth kernels on real 10x Genomics cell data. The lookup pass searches once for every observed barcode in shuffled query order.

| Shuffled barcode lookup | Forthr Cranelift JIT | ccforth | SBCL Lisp-Forth | Gforth fast | pForth |
| --- | ---: | ---: | ---: | ---: | ---: |
| PBMC3k | 12.633 µs | 53.320 µs | 154.609 µs | 274.906 µs | 1,744.227 µs |
| PBMC68k | 675.125 µs | 1,631.000 µs | 8,198.750 µs | 10,798.125 µs | 64,717.500 µs |

Forthr ran the PBMC68k lookup 2.4× as fast as ccforth in this run. The JIT reads the keys at runtime and the runner checks each result against an independent checksum. The report includes QC timing, the Rust interpreter, raw samples, and commands to reproduce the comparison. [Benchmark report](docs/PERFORMANCE-FORTH2012.md)

## Local JSON protocol

`forth protocol` reads one versioned JSON request per line from stdin. It retains a single session for `check`, `run`, `describe_word`, `list_words` and `trace`.

```json
{"version":1,"op":"check","source":": twice ( i64 -- i64 ) dup"}
{"version":1,"op":"run","source":": twice ( i64 -- i64 ) dup + ; 8 twice","record":true}
{"version":1,"op":"attempts","index":0}
{"version":1,"op":"replay_attempt","index":0}
```

A partial check reports an abstract stack and local obligations without running or publishing the source. Suggestions are locally applicable words. Add `record:true` to retain attempts within the protocol quota. A recorded run can be replayed by index if its starting dictionary and scalar inputs fit the retention limits. `snapshot` returns portable dictionary text and its SHA-256. `replay` accepts source, a snapshot (optional), an expected hash (optional), and tagged scalar inputs. The newline protocol caps request and result sizes independently of the library snapshot cap. Protocol input and attempt records stay in the local process.

## Optional execution backends

```sh
printf '2 3 +' | cargo run --locked -p forthr --features wasm -- worker
cargo run --locked -p forthr --features jit -- jit --json '2 3 +'
```

The Wasmtime worker uses a fresh process for one compiled submission. Its language fuel, engine watchdog, and process limits are reported separately. The Cranelift package provides experimental acceleration for an acyclic scalar subset of trusted programs. See the exact profiles and [platform evidence](docs/SAFETY.md).

## Verification

```sh
cargo fmt --all -- --check
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test -p forthr --locked --features wasm,jit
```

See [implementation status](docs/STATUS.md) for observed results, [benchmarks](docs/PERFORMANCE.md) for measured workloads, and [upstream sources](docs/UPSTREAM.md) for provenance. The conventional runtime includes a modified MIT-licensed Forthling. [Third-party notices](THIRD_PARTY_NOTICES.md)
