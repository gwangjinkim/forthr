# Compatibility

`forth standard` and `ff_forth2012::session()` provide the conventional [Forth 2012 profile](FORTH2012.md). Its optional `--jit` accelerates eligible regions and interprets other words in the same session. The table below covers the verified typed dialect and its execution backends.

## Verified typed dialect

| Feature | Reference | Cranelift profile | Wasmtime profile |
| --- | --- | --- | --- |
| `dup drop swap over rot` | Yes | Scalar values | Scalars and local buffer references |
| `+ - * negate / mod` | Wrapping operations and checked signed division | Same | Same |
| `< <= > >= = <> and or not` | Separate Booleans | Same | Same |
| `.` | Bounded decimal output | Unsupported | Bounded import |
| `: ; if else then begin while repeat` | Checked definitions and joins | Acyclic scalar calls | Scalar entry with local buffer operations |
| `recurse` | Bounded explicit guest frames | Unsupported | Bounded frames in supported profile |
| `buf.new buf.len buf.get buf.set buf.free` | Isolate-owned managed buffers | Unsupported | Invocation-owned buffers and checked imports |
| Registered Rust operations | Bounded scalar callback schema and explicit capabilities | Unsupported | Unsupported |
| Addresses, guest FFI, arbitrary return-stack access, dynamic `execute` | Unsupported | Unsupported | Unsupported |

The typed dialect uses case-sensitive names, checked signatures, separate Boolean values and truncating signed division. It covers a selected scalar Gforth subset in independent tests. Traditional Boolean flags and negative division semantics can differ.
