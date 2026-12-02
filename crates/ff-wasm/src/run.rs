use crate::emit::{self, Encoded, Location};
use ff_core::portable::ScalarProgram;
use ff_core::{
    Code, Effects, FUEL_MODEL_VERSION, Limits, PortableBuffers, Report, RuntimeError,
    SEMANTIC_VERSION, Type, Value,
};
use wasmparser::{Validator, WasmFeatures};
use wasmtime::{
    Caller, Config, Engine, Linker, Memory, Module, Store, StoreLimits, StoreLimitsBuilder, Val,
};

const ENGINE_FUEL_MAX: u64 = 256_000_000;
const ENGINE_FUEL_RATIO: u64 = 128;
const ENGINE_FUEL_MIN: u64 = 1_024;
const WASM_STACK_BYTES: usize = 512 * 1024;
const OUTPUT_BYTES_MAX: usize = 16 * 1024 * 1024;

struct Host {
    store_limits: StoreLimits,
    limits: Limits,
    output: String,
    buffers: PortableBuffers,
    buffer_fuel: u64,
}

impl Host {
    fn new(memory_bytes: usize, limits: Limits) -> Self {
        Self {
            store_limits: StoreLimitsBuilder::new()
                .memory_size(memory_bytes)
                .memories(1)
                .table_elements(0)
                .tables(0)
                .instances(1)
                .build(),
            limits,
            output: String::new(),
            buffers: PortableBuffers::new(),
            buffer_fuel: limits.fuel,
        }
    }

    fn print(&mut self, integer: i64) -> i32 {
        let digits = integer.to_string();
        let extra = digits.len() + 1;
        if self
            .output
            .len()
            .checked_add(extra)
            .is_none_or(|end| end > self.limits.output_bytes)
        {
            return emit::OUTPUT_LIMIT;
        }
        if self.output.try_reserve(extra).is_err() {
            return emit::RESOURCE_LIMIT;
        }
        self.output.push_str(&digits);
        self.output.push(' ');
        emit::OK
    }

    fn buffer(&mut self, tag: i32, arity: i32, raw: [i64; 3], fuel: i64) -> (i32, i64, i64) {
        let mut remaining = fuel as u64;
        let Some(operation) = emit::buffer_operation(tag) else {
            return (emit::RESOURCE_LIMIT, 0, self.buffer_fuel as i64);
        };
        let input_len = operation.signature().0.len();
        if remaining > self.buffer_fuel
            || usize::try_from(arity) != Ok(input_len)
            || raw
                .get(input_len..)
                .is_none_or(|padding| padding.iter().any(|&value| value != 0))
        {
            return (emit::RESOURCE_LIMIT, 0, self.buffer_fuel as i64);
        }
        let result = self
            .buffers
            .run(operation, &raw[..input_len], &self.limits, &mut remaining);
        self.buffer_fuel = remaining;
        let (status, value) = match result {
            Ok(value) => (emit::OK, value.unwrap_or_default()),
            Err(code) => (
                match code {
                    Code::InvalidHandle => emit::BUFFER_INVALID,
                    Code::StaleHandle => emit::BUFFER_STALE,
                    Code::OutOfBounds => emit::BUFFER_BOUNDS,
                    Code::IntegerOverflow => emit::OVERFLOW,
                    Code::FuelExhausted => emit::FUEL_EXHAUSTED,
                    Code::HeapLimit => emit::BUFFER_HEAP_LIMIT,
                    _ => emit::RESOURCE_LIMIT,
                },
                0,
            ),
        };
        (status, value, remaining as i64)
    }
}

/// Execute the verified program with a default independent Wasmtime budget.
pub fn run(
    program: &ScalarProgram,
    inputs: &[Value],
    limits: Limits,
) -> Result<Report, RuntimeError> {
    let watchdog = limits
        .fuel
        .saturating_mul(ENGINE_FUEL_RATIO)
        .clamp(ENGINE_FUEL_MIN, ENGINE_FUEL_MAX);
    run_with_watchdog(program, inputs, limits, watchdog)
}

/// Execute with a caller-selected Wasmtime instruction budget in engine units.
///
/// Exhausting this budget reports `EngineResourceLimit`. Canonical language
/// budget exhaustion reports `FuelExhausted` independently.
pub fn run_with_watchdog(
    program: &ScalarProgram,
    inputs: &[Value],
    limits: Limits,
    engine_fuel: u64,
) -> Result<Report, RuntimeError> {
    let failure = |code| {
        runtime_error(
            code,
            Location::default(),
            String::new(),
            Effects::default(),
            limits.fuel,
            limits.fuel,
        )
    };
    let resource = |_| failure(Code::EngineResourceLimit);
    if !inputs
        .iter()
        .map(|value| value.ty())
        .eq(program.inputs().iter().copied())
    {
        return Err(failure(Code::TypeMismatch));
    }
    if engine_fuel > ENGINE_FUEL_MAX
        || limits.output_bytes > OUTPUT_BYTES_MAX
        || program
            .inputs()
            .iter()
            .chain(program.outputs())
            .any(|ty| !matches!(ty, Type::I64 | Type::Bool))
    {
        return Err(failure(Code::BackendUnsupported));
    }
    let encoded = emit::encode(program, limits).map_err(failure)?;
    validate(&encoded).map_err(failure)?;

    let mut config = Config::new();
    config
        .consume_fuel(true)
        .max_wasm_stack(WASM_STACK_BYTES)
        .memory_reservation(encoded.memory_bytes as u64)
        .memory_reservation_for_growth(0)
        .memory_guard_size(emit::PAGE_BYTES as u64)
        .memory_may_move(false)
        .wasm_multi_memory(false)
        .wasm_memory64(false)
        .wasm_multi_value(encoded.has_buffers)
        .wasm_relaxed_simd(false)
        .wasm_simd(false);
    let engine = Engine::new(&config).map_err(resource)?;
    let module = Module::new(&engine, &encoded.bytes).map_err(resource)?;
    let mut imports = module.imports();
    let allowed: &[&str] = if encoded.has_buffers {
        &["print", "buffer"]
    } else {
        &["print"]
    };
    if allowed.iter().any(|&name| {
        imports
            .next()
            .is_none_or(|entry| entry.module() != "forth" || entry.name() != name)
    }) || imports.next().is_some()
    {
        return Err(failure(Code::BackendUnsupported));
    }

    let mut store = Store::new(&engine, Host::new(encoded.memory_bytes, limits));
    store.limiter(|host| &mut host.store_limits);
    store.set_fuel(engine_fuel).map_err(resource)?;
    let mut linker = Linker::new(&engine);
    linker
        .func_wrap(
            "forth",
            "print",
            |mut caller: Caller<'_, Host>, integer: i64| caller.data_mut().print(integer),
        )
        .map_err(resource)?;
    if encoded.has_buffers {
        linker
            .func_wrap(
                "forth",
                "buffer",
                |mut caller: Caller<'_, Host>,
                 tag: i32,
                 arity: i32,
                 a: i64,
                 b: i64,
                 c: i64,
                 fuel: i64| {
                    caller.data_mut().buffer(tag, arity, [a, b, c], fuel)
                },
            )
            .map_err(resource)?;
    }
    let instance = linker.instantiate(&mut store, &module).map_err(resource)?;
    let memory = instance
        .get_memory(&mut store, "stack")
        .ok_or_else(|| failure(Code::BackendUnsupported))?;
    let depth_global = instance
        .get_global(&mut store, "depth")
        .ok_or_else(|| failure(Code::BackendUnsupported))?;
    let fuel_global = instance
        .get_global(&mut store, "fuel")
        .ok_or_else(|| failure(Code::BackendUnsupported))?;
    let current_global = instance
        .get_global(&mut store, "current")
        .ok_or_else(|| failure(Code::BackendUnsupported))?;
    let entry = instance
        .get_typed_func::<(), i32>(&mut store, "run")
        .map_err(resource)?;

    // Oversized inputs fail in Wasm after the first reservation, without a preliminary write.
    if inputs.len() <= limits.operand_stack {
        for (index, &input) in inputs.iter().enumerate() {
            let bits = emit::scalar_bits(input).ok_or_else(|| failure(Code::BackendUnsupported))?;
            memory
                .write(&mut store, index * emit::CELL_BYTES, &bits.to_le_bytes())
                .map_err(|_| failure(Code::EngineResourceLimit))?;
        }
    }

    let status = entry.call(&mut store, ());
    let remaining = match fuel_global.get(&mut store) {
        // A watchdog can stop the module after an import commits but before
        // its result is copied into the guest fuel global.
        Val::I64(value) if value as u64 <= limits.fuel => {
            (value as u64).min(store.data().buffer_fuel)
        }
        _ => return Err(failure(Code::EngineResourceLimit)),
    };
    let location = match current_global.get(&mut store) {
        Val::I32(value) => usize::try_from(value)
            .ok()
            .and_then(|step| encoded.locations.get(step))
            .copied()
            .unwrap_or_default(),
        _ => Location::default(),
    };
    let result = match status {
        Ok(emit::OK) => {
            let depth = depth_global.get(&mut store);
            read_stack(&store, memory, depth, program.outputs())
        }
        Ok(emit::FUEL_EXHAUSTED) => Err(Code::FuelExhausted),
        Ok(emit::STACK_LIMIT) => Err(Code::StackLimit),
        Ok(emit::CALL_LIMIT) => Err(Code::CallDepthLimit),
        Ok(emit::DIV_ZERO) => Err(Code::DivisionByZero),
        Ok(emit::OVERFLOW) => Err(Code::IntegerOverflow),
        Ok(emit::OUTPUT_LIMIT) => Err(Code::OutputLimit),
        Ok(emit::BUFFER_INVALID) => Err(Code::InvalidHandle),
        Ok(emit::BUFFER_STALE) => Err(Code::StaleHandle),
        Ok(emit::BUFFER_BOUNDS) => Err(Code::OutOfBounds),
        Ok(emit::BUFFER_HEAP_LIMIT) => Err(Code::HeapLimit),
        _ => Err(Code::EngineResourceLimit),
    };
    let host = store.into_data();
    let effects = Effects {
        live_objects: host.buffers.live_objects(),
        live_bytes: host.buffers.live_bytes(),
        ..Effects::default()
    };
    match result {
        Ok(stack) => Ok(Report {
            stack,
            output: host.output,
            effects,
            fuel_used: limits.fuel - remaining,
            fuel_remaining: remaining,
            engine: "wasmtime",
            semantic_version: SEMANTIC_VERSION,
            fuel_model_version: FUEL_MODEL_VERSION,
        }),
        Err(code) => Err(runtime_error(
            code,
            location,
            host.output,
            effects,
            limits.fuel,
            remaining,
        )),
    }
}

fn validate(encoded: &Encoded) -> Result<(), Code> {
    let mut features = WasmFeatures::MUTABLE_GLOBAL;
    if encoded.has_buffers {
        features |= WasmFeatures::MULTI_VALUE;
    }
    Validator::new_with_features(features)
        .validate_all(&encoded.bytes)
        .map(|_| ())
        .map_err(|_| Code::BackendUnsupported)
}

fn read_stack(
    store: &Store<Host>,
    memory: Memory,
    depth: Val,
    types: &[Type],
) -> Result<Vec<Value>, Code> {
    let Val::I32(depth) = depth else {
        return Err(Code::EngineResourceLimit);
    };
    if usize::try_from(depth) != Ok(types.len()) {
        return Err(Code::EngineResourceLimit);
    }
    let byte_count = types
        .len()
        .checked_mul(emit::CELL_BYTES)
        .ok_or(Code::EngineResourceLimit)?;
    let bytes = memory
        .data(store)
        .get(..byte_count)
        .ok_or(Code::EngineResourceLimit)?;
    let mut result = Vec::new();
    result
        .try_reserve_exact(types.len())
        .map_err(|_| Code::EngineResourceLimit)?;
    let (cells, _) = bytes.as_chunks::<{ emit::CELL_BYTES }>();
    for (&slot, ty) in cells.iter().zip(types) {
        let bits = i64::from_le_bytes(slot);
        let value = match (ty, bits) {
            (Type::I64, integer) => Value::I64(integer),
            (Type::Bool, 0) => Value::Bool(false),
            (Type::Bool, 1) => Value::Bool(true),
            _ => return Err(Code::EngineResourceLimit),
        };
        result.push(value);
    }
    Ok(result)
}

fn runtime_error(
    code: Code,
    location: Location,
    output: String,
    effects: Effects,
    initial: u64,
    remaining: u64,
) -> RuntimeError {
    RuntimeError {
        code,
        span: location.span,
        source_id: location.source_id,
        word_version: location.word_version,
        output,
        effects,
        fuel_used: initial - remaining,
        fuel_remaining: remaining,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ff_core::Session;
    use wasmparser::{Operator, Parser, Payload};

    #[test]
    fn module_has_structured_wasm_and_only_the_allowed_import() {
        let limits = Limits::default();
        let mut session = Session::new(limits);
        let module = session
            .compile(
                "5 begin dup 0 > while 1 - repeat true if 2 + else 3 + then",
                &[],
            )
            .unwrap();
        let module = session.publish(module).unwrap();
        let program = session.scalar_program(&module).unwrap();
        let encoded = emit::encode(&program, limits).unwrap();
        validate(&encoded).unwrap();

        let module = Module::new(&Engine::default(), &encoded.bytes).unwrap();
        let imports: Vec<_> = module
            .imports()
            .map(|entry| (entry.module().to_owned(), entry.name().to_owned()))
            .collect();
        assert_eq!(imports, [("forth".to_owned(), "print".to_owned())]);

        let mut found_if = false;
        let mut found_loop = false;
        let mut found_add = false;
        let mut found_grow = false;
        for payload in Parser::new(0).parse_all(&encoded.bytes) {
            if let Payload::CodeSectionEntry(function) = payload.unwrap() {
                for operation in function.get_operators_reader().unwrap() {
                    match operation.unwrap() {
                        Operator::If { .. } => found_if = true,
                        Operator::Loop { .. } => found_loop = true,
                        Operator::I64Add => found_add = true,
                        Operator::MemoryGrow { .. } => found_grow = true,
                        _ => {}
                    }
                }
            }
        }
        assert!(found_if && found_loop && found_add && !found_grow);
    }

    #[test]
    fn buffer_module_imports_only_output_and_managed_buffers() {
        let limits = Limits::default();
        let mut session = Session::new(limits);
        let module = session.compile("1 buf.new buf.free", &[]).unwrap();
        let module = session.publish(module).unwrap();
        let program = session.wasm_program(&module).unwrap();
        let encoded = emit::encode(&program, limits).unwrap();
        validate(&encoded).unwrap();
        let module = Module::new(&Engine::default(), &encoded.bytes).unwrap();
        let imports: Vec<_> = module
            .imports()
            .map(|entry| (entry.module().to_owned(), entry.name().to_owned()))
            .collect();
        assert_eq!(
            imports,
            [
                ("forth".to_owned(), "print".to_owned()),
                ("forth".to_owned(), "buffer".to_owned()),
            ]
        );
    }

    #[test]
    fn buffer_import_validates_abi_before_committing_work() {
        let mut host = Host::new(
            0,
            Limits {
                fuel: 7,
                ..Limits::default()
            },
        );
        let invalid = (emit::RESOURCE_LIMIT, 0, 7);
        assert_eq!(host.buffer(-1, 1, [2, 0, 0], 5), invalid);
        assert_eq!(host.buffer(0, 2, [2, 0, 0], 5), invalid);
        assert_eq!(host.buffer(0, 1, [2, 3, 0], 5), invalid);
        assert_eq!(host.buffers.live_objects(), 0);

        let (status, token, remaining) = host.buffer(0, 1, [2, 0, 0], 5);
        assert_eq!((status, remaining), (emit::OK, 3));
        assert_eq!(
            host.buffer(4, 1, [token, 0, 0], 4),
            (emit::RESOURCE_LIMIT, 0, 3)
        );
        assert_eq!(
            host.buffer(4, 1, [0, 0, 0], 2),
            (emit::BUFFER_INVALID, 0, 2)
        );
        assert_eq!(host.buffers.live_bytes(), 16);
        assert_eq!(host.buffer(4, 1, [token, 0, 0], 1), (emit::OK, 0, 1));
        assert_eq!(host.buffers.live_objects(), 0);
    }
}
