# Scripted feedback pilot

The frozen task corpus and evaluator hashes are in [SHA256SUMS](SHA256SUMS). Run from the repository root with Rust 1.99.0.

```sh
sha256sum -c experiments/feedback/SHA256SUMS
cargo test --locked -p forthr-core --test feedback
```

Four hand-authored attempts cover a scalar type error, a branch join error, a loop invariant error and a type-correct recursive program that exhausts call depth. The retained corpus includes each failed source and its scripted repair. The independent expected outputs check the repairs at execution time.

This exercise measured whether the checker and runtime expose the required failure classes. There was no model inference, paired text/structured comparison, token cost or measured model improvement. Forthling embedding and its seven-case direct Rust comparison are recorded in [the upstream ledger](../../docs/UPSTREAM.md).
