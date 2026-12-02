# Forthling 0.2.5

The original Rust and Forth sources are from the published MIT crate, SHA-256
`83363f41505400503506df731e9f744f34ef29a3f62f424edffbb23cf4d3a1fd`, at upstream
revision `4787f5b303f8ffaee0352b5b36102360a626c93a`. The original license is
included. Cargo packaging metadata selects the library. The compiler hook in
`src/native.rs` projects an eligible subset of the original threaded code and
leaves interpretation in charge of the dictionary and all other words.

The local bootstrap loads `src/bootstrap.fs` with the Rust seed before it
installs host facilities and loads `src/prelude.fs`. Bootstrap changes are in
`src/lib.rs`, `src/stack.rs`, and the registration files under `src/words`.
