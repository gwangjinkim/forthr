use std::{env, fs, path::PathBuf};

fn main() {
    let manifest =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("Cargo manifest directory"));
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo output directory"));
    // Cargo gives a published crate its own lockfile. A source checkout
    // uses the workspace lockfile for the same replay metadata.
    let packaged = manifest.join("Cargo.lock");
    let lockfile = if packaged.is_file() {
        packaged
    } else {
        manifest.join("../../Cargo.lock")
    };
    println!("cargo:rerun-if-changed={}", lockfile.display());
    fs::copy(lockfile, output.join("dependency-lock"))
        .expect("copy Cargo.lock for replay metadata");
}
