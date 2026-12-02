# Third-party notices

The implementation and original fixtures use this project's dual license. The repository includes dependencies through Cargo. [Cargo.lock](Cargo.lock) records the resolved packages and their checksums, and the [provenance manifest](third_party/manifest.toml) lists the direct dependencies and design references. Upstream dependency license files remain with their published packages.

Cranelift and Wasmtime use Apache-2.0 with the LLVM exception. The Wasm encoder and validator packages offer Apache-2.0 with the LLVM exception, Apache-2.0, or MIT. The Serde, JSON and SHA-2 packages offer MIT or Apache-2.0.

The conventional Forth runtime vendors a modified copy of [Forthling 0.2.5](https://github.com/DeSchaker/forthling) under the MIT license, with its [original license](third_party/forthling/LICENSE). The [upstream ledger](docs/UPSTREAM.md) records its source revision and local changes.

The [PBMC3k replay example](examples/single-cell-qc/README.md) includes one row of derived metrics and its barcode from the 10x Genomics PBMC3k dataset under CC BY 4.0.
