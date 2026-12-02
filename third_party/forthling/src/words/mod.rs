//! The primitives, grouped by kind of word.

use crate::*;

mod block;
mod console;
mod control;
mod define;
mod double;
mod facility;
mod file;
pub(crate) mod float;
mod heap;
mod inspect;
mod locals;
mod memory;
mod search;
mod stack;
mod string;
mod system;
mod tools;
mod xchar;

/// The Rust words needed to compile the Forth bootstrap.
pub(crate) fn install_seed(f: &mut Forth) {
    f.variable("BASE", BASE_ADDR);
    f.variable("STATE", STATE_ADDR);
    f.variable(">IN", IN_ADDR);
    stack::install_seed(f);
    double::install_seed(f);
    define::install_seed(f);
    control::install_seed(f);
    string::install_comments(f);
}

/// Adds host facilities and low-level words used by the library prelude.
pub(crate) fn install_facilities(f: &mut Forth) {
    f.variable("BLK", BLK_ADDR);
    f.variable("SCR", SCR_ADDR);
    stack::install_remaining(f);
    double::install(f);
    memory::install(f);
    console::install(f);
    define::install(f);
    control::install(f);
    string::install(f);
    tools::install(f);
    system::install(f);
    file::install(f);
    facility::install(f);
    heap::install(f);
    inspect::install(f);
    crate::help::install(f);
    locals::install(f);
    search::install(f);
    block::install(f);
    xchar::install(f);
    float::install(f);
}

/// Compiler metadata used by the Forth-written words in the prelude.
pub(crate) fn install_prelude_helpers(f: &mut Forth) {
    f.prim("(COMPILE-ONLY)", |f| {
        if f.fence != 0 {
            return Err(Throw::new(UNSUPPORTED));
        }
        f.dict.last_mut().unwrap().compile_only = true;
        Ok(())
    });
    f.compile_prim("(REQUIRE-DEST)", |f| match f.ctrl.last() {
        Some(Ctrl::Dest(_)) => Ok(()),
        _ => Err(Throw::new(CONTROL_MISMATCH)),
    });
}
