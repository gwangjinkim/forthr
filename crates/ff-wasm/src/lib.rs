#![forbid(unsafe_code)]

//! Wasmtime execution for the verifier's scalar and managed-buffer profile.
//!
//! The engine compiles a sealed projection to private Wasm bytes for
//! each invocation. It exposes no entry point for caller-supplied Wasm or
//! native artifacts. Environment-level containment belongs to the worker.

mod emit;
mod run;

pub use run::{run, run_with_watchdog};
