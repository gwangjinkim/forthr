#![forbid(unsafe_code)]

//! Rust embedding interfaces for Forthr.

pub use ff_core::*;

/// The conventional Forth runtime for trusted source and host extensions.
pub mod standard {
    pub use ff_forth2012::*;
}
