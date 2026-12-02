# Forth 2012 profile

`forth standard` and `ff_forth2012::session()` implement conventional Forth in Rust. The profile follows the Forth 2012 edition published on 10 November 2014. Its 13 word sets and their published extensions account for 450 glossary entries and 435 distinct words. The typed language contract in [SPEC.md](SPEC.md) continues to govern `ff-core`, the verifier, and its backends. [Published Forth 2012 specification](https://www.complang.tuwien.ac.at/forth/ansforth-cvs/documents/forth-2012.pdf)

## Run and embed

```sh
cargo build --locked -p forthr
target/debug/forth standard example.fs
target/debug/forth standard --blocks work.fb first.fs second.fs
target/debug/forth standard --memory 4M large-program.fs
printf ': square dup * ; 7 square . cr\n' | target/debug/forth standard
```

With no files the command reads standard input and shows prompts on a terminal. Files share one dictionary in argument order. `QUIT` returns to terminal input. An uncaught batch error reports a Forth exception and returns exit status 3. Source files and CLI paths use UTF-8. The default block file is `blocks.fb` in the current directory. Supply `--blocks` to choose the file or `--memory` to change the default 1 MiB data-space and heap capacity.

```rust
let mut forth = ff_forth2012::session();
forth.interpret(": square dup * ; 7 square").unwrap();
assert_eq!(forth.stack(), &[49]);
```

An embedder can supply `Input` for terminal operations and `MemoryFs` for files. Use `include` for multi-line file source when words such as `REFILL` need to advance within that source. Terminal words read through the selected `Input`.

The profile uses Forthling 0.2.5 for the conventional stacks, compiler, virtual data space, and standard facilities. Cells are 64-bit little-endian, `TRUE` is all bits set, name lookup folds ASCII case, and signed division rounds toward negative infinity. Terminal input, UTF-8, file I/O, block storage, floating-point options, and ambiguous conditions follow the upstream Section 4 system documentation, with the command and programming-tools specifics described here. [Pinned Forthling system documentation](https://github.com/DeSchaker/forthling/blob/4787f5b303f8ffaee0352b5b36102360a626c93a/COMPLIANCE.md)

## Bootstrapping in Forth

The Rust seed installs **29 words**, including the `BASE`, `STATE`, and `>IN` system cells. It provides the text and compiler entry points, core stack and cell operations, and the branch compiler needed by [`bootstrap.fs`](../third_party/forthling/src/bootstrap.fs). That file compiles **41 definitions in Forth** before the engine installs the rest of the host facilities and loads [`prelude.fs`](../third_party/forthling/src/prelude.fs). Moving `COUNT` to the prelude and defining `2*` with a shift remove `C@` and `*` from the initial seed.

Forty-four former Rust primitives now come from Forth across the two stages. They include `>`, `COUNT`, `S>D`, `M*`, `XCHAR+`, `FLUSH`, and the `WHILE` and `REPEAT` compiler words. The control words compose earlier branch primitives through `POSTPONE`. Two private compiler hooks check control-stack markers and assign compile-only metadata. The JIT inlines eligible calls through source definitions. Rust provides the parser, dictionary storage, checked atomic memory operations such as `2!`, and native services such as file and terminal I/O.

## Programming tools

`ASSEMBLER` and `EDITOR` each replace the first word list in the search order. Use `ALSO ASSEMBLER` or `ALSO EDITOR` to retain access to the current list below it, and `PREVIOUS` to return. The editor provides `LINE@ ( block line -- c-addr u )`, `LINE! ( c-addr u block line -- )`, and `WIPE-BLOCK ( block -- )`. Lines are numbered 0 through 15 and are 64 bytes wide. `LINE!` pads short lines with spaces and `SAVE-BUFFERS` writes dirty blocks to the backing file.

The assembly target is a virtual stack machine defined by this profile. Its instructions are encoded as bytes in Forth data space and executed by a Rust interpreter. Assembly uses case-insensitive mnemonics through `END-CODE`. `CODE` creates a named instruction sequence. `;CODE` ends a colon defining word and supplies the instruction sequence used by its `CREATE` children. `BODY` pushes the executing child's data-field address. The assembly parser uses the assembler word list directly and leaves the caller's search order in place.

| Instruction | Stack effect or behavior |
| --- | --- |
| `END-CODE` | Return from the code word |
| `LIT n` | Push a signed decimal cell encoded in the instruction stream |
| `BODY` | Push the data-field address of a `;CODE` child |
| `FETCH`, `STORE` | Read and write a cell at a checked guest byte address, like `@` and `!` |
| `DUP`, `DROP`, `SWAP` | Manipulate the data stack |
| `ADD`, `SUB`, `MUL`, `XOR` | Use wrapping cell arithmetic and bitwise XOR |

```forth
CODE twice DUP ADD END-CODE
21 twice .

: counter CREATE , ;CODE
  BODY FETCH LIT 1 ADD DUP BODY STORE
END-CODE
40 counter ticket
ticket . ticket . CR
```

The program prints `42 41 42`. Assembly can span lines in a file or on the terminal. A missing `END-CODE` throws `-16`, an unknown mnemonic throws `-13`, and a malformed literal throws `-24`. Executing a definition whose assembly was interrupted throws `-22`. `BODY` in an ordinary `CODE` word throws `-31`. Programs that use assembly mnemonics have an environmental dependency on this virtual instruction set. [Programming-Tools word set](https://forth-standard.org/standard/tools)

## Verification

The conformance runner checks the published glossary against the live dictionary, runs the pinned committee tests in fresh temporary directories, and checks for completion and zero errors. Floating-point tests and Extended-Character tests run separately. Cargo tests exercise the assembly target, the block editor, the CLI and the typed engine. Display facilities that depend on a physical terminal can require manual verification. The suite supplies evidence for the recorded platform and workload. The standard's system documentation and environmental requirements apply independently of test results. [Compliance and labeling](https://forth-standard.org/standard/label) · [Forth 2012 test-suite scope](https://forth-standard.org/standard/testsuite)

The runner requires Ruby, `tar`, and Poppler's `pdftotext`. Supply the committee's `v0.15.0` archive at commit `9773f84dd12390f342d37195da8848b04e1f4a23` and the published PDF above. The runner verifies both SHA-256 hashes. Choose an unused path for its logs. [Pinned test archive](https://codeload.github.com/Forth-Standard/forth-standard-test-suite/tar.gz/9773f84dd12390f342d37195da8848b04e1f4a23)

```sh
cargo build --locked -p forthr
ruby crates/ff-forth2012/conformance/verify.rb \
  /path/to/suite.tar.gz /path/to/forth-2012.pdf \
  target/debug/forth /path/to/new-log-directory
```

## Performance

Build the CLI with `cargo build --release --locked -p forthr` for timed workloads. The release profile enables the link-time optimization and single codegen unit used by Forthling's standalone release build. See the [cross-engine benchmarks](PERFORMANCE-FORTH2012.md) for four shared programs, raw samples, and reproduction commands.

### Cranelift JIT

```sh
cargo run --release --locked -p forthr --features jit -- \
  standard --jit --jit-stats program.fs
```

`--jit` enables native execution after the conventional Forth text interpreter compiles a definition. Eligible user words compile on first use. The backend inlines acyclic calls, gives data and counted-loop cells SSA values, and supports a bounded set of stack, arithmetic, branch, loop and checked memory operations. Definitions with dynamic dispatch, compiler actions, I/O or other unsupported semantics execute through the interpreter in the same session. Program source and word lookup use ordinary Forth 2012. The embedder can call `ff_forth2012::enable_jit` before loading source.

The lowerer reuses comparisons when a branch consumes the flag, while flags used as cells retain Forth's all-bits-set true value. Small pure `IF` regions can lower to machine selects with the step count and peak from the taken path. Fixed guest cells can stay in SSA between accesses when the compiler rules out partially overlapping stores. Stores still write through to guest memory so dynamic aliases observe them.

The compiler can replace a pure unit-countdown loop with an exact threshold count after proving its original control flow and stack changes. It can also prove that a read-only narrowing search stays within a single checked guest-memory span. Power-of-two search widths can use a halved stride and reconstruct the original decisions from the final offset. Both optimizations retain the original result, logical steps and peak stack depth. They apply to matching compiled operations regardless of word name and leave other loops on the general native or interpreted paths.

For a straight-line counted scan, the compiler can prove that every load reads a fixed offset from a row with a constant positive stride and an invariant base. One guard checks the nonnegative index range, its full memory span, and its logical step cost. The native loop advances a pointer and can pair adjacent cell loads. The proof uses the compiled address expressions and runtime bounds. The loop still computes with the bytes it loads, including unaligned cells and full-width wrapping arithmetic. Signed comparisons against two constant bounds can also use one unsigned range test while preserving Forth flags.

An independent wrapping sum can use separate partial sums across four rows and pair contiguous loads across row boundaries. A checked binary lookup can use rank accounting for a small, hinted literal width. The immutable accounting table contains search-tree path lengths and right-turn counts. The compiler owns that table for the executable region's lifetime, and a width check bounds both table indexing and the search. Other widths use the general checked search.

When two comparisons contribute distinct mask bits to `OR`, the JIT can form the bits directly with conditional selects. Other operands keep the general bitwise operation.

`--jit-stats` writes native executions, logical steps, retries and currently cached word names to standard error. Tracing, debugging and configured interpreter limits use the interpreter. When a native memory guard or iteration bound rejects an execution, the JIT restores any modified guest cells and retries in the interpreter, which reports the conventional Forth result or exception. `MARKER`, `FORGET` and changes to `DOES>` invalidate cached code.

This is a trusted-code backend for little-endian 64-bit macOS and Linux on AArch64 or x86-64. The generated code uses a checked guest-memory ABI and bounded regions. The conformance runner accepts `--jit` as its first argument to exercise this mode. The Forth assembler documented above remains available through the same session.
