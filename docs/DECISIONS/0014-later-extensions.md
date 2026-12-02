# 0014 — Later extensions follow workload evidence

Reviewed against the checked threshold and managed-buffer workloads and the scripted repair corpus.

- **M10.** The four repairs, threshold rule and benchmark workloads have checked definitions with the existing vocabulary. There is no measured authoring failure that calls for inference, locals, quotations, mutual recursion or compile-time execution. Keep those proposals gated on a concrete task.
- **M11.** The measured workloads use fixed-width integer filtering and checked buffer access. They do not require floating-point semantics, matrix data, parallel disjoint views or async orchestration. Additional numerical or concurrency dependencies would add a boundary without solving an observed workload problem.
- **M12.** Revisit AOT, C emission, affine values or check removal when backend or buffer measurements identify an unmet requirement. Use the selected measurement as that experiment's acceptance criterion.

The initial native gate produced a 30.9 µs median for the timed threshold filter with guest calls, with matching results and semantic fuel. Native compilation took 396 µs at the median. The direct Rust and SBCL timings leave a gap on the unmetered arithmetic case, and the current benchmark does not attribute that gap or show an unmet deployment target. The observed result supports retaining the optional Cranelift tier while deferring LLVM/AOT, C emission and ownership changes.
