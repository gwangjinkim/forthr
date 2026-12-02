# Upstream source ledger

Exact revisions, paths and roles are in [the provenance manifest](../third_party/manifest.toml). The implementation plan's source register records the preparation review and project links. Independent implementation-session review on 2026-12-01 compared Forthling, Ferth and Mnemos Forth3 with the required boundaries. [ADR 0015](DECISIONS/0015-verified-core.md) records the decision.

Forthling compiles ordinary calls to resolved execution tokens, supports a bounded profile and offers typed Rust callbacks. Its guest cells lack static type checks and its instruction fuel does not provide block reservations. Ferth uses checked caller-supplied linear memory in its default configuration and yields to host builtins. Mnemos Forth3 is a later embedding reference with raw-pointer internals. The plan's earlier reading identified rtForth's embedding separation, Factor's abstract stack checks, Gforth's primitive and fast-dispatch design, and ccforth's virtual stack. The implementation independently defines its guest semantics.

Direct shell GitHub access could not resolve the hostname. The source review used the GitHub connector for the pinned candidates. No test or performance result is inferred from reading their source.

The independent reviewer also checked published sources at the original pinned revisions and the three additional Rust references in the ledger. Gforth 0.7.3 produced 5 for `2 3 +`. Its default `-7 3 /mod` yielded quotient -3 and remainder 2, confirming that negative division is outside the common oracle subset.

## Executed embedding references

Both releases were fetched into a disposable Cargo project with default features disabled. The locked offline run used Rust 1.99.0 on macOS arm64. The package artifacts were checked against Cargo.lock and independently hashed. The release commits differ from the source-survey revisions above.

| Release | Published revision | SHA-256 | Outcome |
| --- | --- | --- | --- |
| Forthling 0.2.5 | `4787f5b303f8ffaee0352b5b36102360a626c93a` | `83363f41505400503506df731e9f744f34ef29a3f62f424edffbb23cf4d3a1fd` | Square printed 49. Sandboxed typed Rust cube callback printed 27. |
| Ferth 0.2.0 | `e9b191fce1732d851cdf699204b6518a582640a1` | `eba78454f08bb1a9d0a078116c8ccfebf8c1de717c8ce9fc56be3ae081aae1a5` | Caller-supplied 65,536-byte memory and null host produced `[2, 4, 16, 256]`. |

A sandboxed Forthling rule loaded numeric `SCORE` and `ENABLED` from a host record. `: THRESHOLD ( score enabled -- flag ) IF 70 >= ELSE DROP 0 THEN ;` matched the independent Rust expression `enabled && score >= 70` in seven cases including the threshold, extreme values and disabled records. `80 2 THRESHOLD` returned the Forth true flag `-1` because the argument comment does not enforce a guest Boolean type. This was a compatibility check with no throughput or model comparison. Examples remain external references and no text or implementation was incorporated.

## Forth 2012 profile

The separate `ff-forth2012` crate links the MIT-licensed Forthling 0.2.5 release recorded above. The workspace vendors the [release source and license](../third_party/forthling/README.md) to expose resolved bytecode and dispatch hooks for Cranelift. The hook lives in `src/native.rs`, with integration in `lib.rs`, `dictionary.rs`, `run.rs` and `sandbox.rs`. The staged bootstrap adds `src/bootstrap.fs` and separates seed registration in `src/words` from facility registration and the library prelude. The prelude includes Forth translations of upstream control-flow, arithmetic, character and I/O words under the vendor license. The [Forth 2012 test suite](https://github.com/Forth-Standard/forth-standard-test-suite/tree/9773f84dd12390f342d37195da8848b04e1f4a23) is an external oracle. It is supplied to the [runner](../crates/ff-forth2012/conformance/verify.rb) and extracted into disposable storage. The project adds its own Extended-Character, Programming-Tools, bootstrap and native differential tests.
