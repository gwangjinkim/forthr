#![forbid(unsafe_code)]

//! Conventional Forth with the facilities of the host process.

mod tools;

pub use forthling::cli::parse_size as parse_memory_size;
pub use forthling::{Cell, Forth, Input, MemoryFs, NativeFs, QUIT, Throw};

/// Creates a conventional Forth session using native files and terminal I/O.
#[must_use]
pub fn session() -> Forth {
    session_with_memory(forthling::DEFAULT_MEMORY)
}

/// Creates a session with an explicit capacity for data space and the heap.
///
/// # Panics
/// The size must be an integral number of cells between the limits accepted
/// by [`parse_memory_size`].
#[must_use]
pub fn session_with_memory(bytes: usize) -> Forth {
    let mut forth = Forth::with_memory(bytes);
    forth.install(&tools::ProgrammingTools);
    forth
}

/// Enables Cranelift for subsequent definitions in a trusted session.
///
/// # Errors
/// The backend must be compiled in and support the host architecture.
pub fn enable_jit(forth: &mut Forth) -> Result<(), &'static str> {
    #[cfg(feature = "jit")]
    {
        let compiler =
            ff_forth2012_jit::Compiler::new().ok_or("standard JIT is unavailable on this host")?;
        forth.enable_native(Box::new(compiler));
        Ok(())
    }
    #[cfg(not(feature = "jit"))]
    {
        let _ = forth;
        Err("standard --jit requires a build with the jit feature")
    }
}
