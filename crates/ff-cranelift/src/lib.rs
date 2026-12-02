//! Optional native code for trusted, verified scalar programs.
#![deny(unsafe_op_in_unsafe_fn)]

mod graph;
mod lower;

use cranelift_codegen::control::ControlPlane;
use cranelift_codegen::ir::types::{I32, I64};
use cranelift_codegen::ir::{AbiParam, UserFuncName};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};
use cranelift_jit::{JITBuilder, JITModule};
use cranelift_module::{Linkage, Module, default_libcall_names};
use ff_core::portable::ScalarProgram;
use ff_core::{
    Code, Effects, FUEL_MODEL_VERSION, Limits, Report, RuntimeError, SEMANTIC_VERSION, Type, Value,
};
use graph::{Graph, Location, MAX_STACK};
use lower::Fault;
use std::sync::atomic::{AtomicUsize, Ordering};

const MAX_CODE_BYTES: usize = 256 * 1024;
const MAX_NATIVE_FRAME_BYTES: usize = 4096;
const FRAME_ABI_OVERHEAD: usize = 256;
const MAX_LIVE_MODULES: usize = 64;
static LIVE_MODULES: AtomicUsize = AtomicUsize::new(0);

type Entry = unsafe extern "C" fn(
    inputs: *const i64,
    outputs: *mut i64,
    state: *mut u64,
    fuel: u64,
    operand_limit: u64,
    frame_limit: u64,
) -> u32;

struct Owner {
    module: Option<JITModule>,
}

impl Owner {
    fn new(module: JITModule) -> Result<Self, Code> {
        LIVE_MODULES
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |live| {
                (live < MAX_LIVE_MODULES).then_some(live + 1)
            })
            .map_err(|_| Code::EngineResourceLimit)?;
        Ok(Self {
            module: Some(module),
        })
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        if let Some(module) = self.module.take() {
            // The only callable stays inside Compiled. Drop needs exclusive
            // ownership, so no call can be active or occur after this point.
            unsafe { module.free_memory() };
            LIVE_MODULES.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

/// A finalized native function and its private executable-code allocation.
pub struct Compiled {
    _owner: Owner,
    entry: Entry,
    inputs: Vec<Type>,
    outputs: Vec<Type>,
    locations: Vec<Location>,
    code_bytes: usize,
    native_stack_bytes: usize,
}

/// Lower a verified, output-free scalar program for a trusted host.
///
/// The supported profile inlines bounded acyclic calls and rejects guest
/// recursion, buffers and output. Code is owned by the returned handle.
pub fn compile(program: &ScalarProgram) -> Result<Compiled, Code> {
    if !cfg!(all(
        any(target_os = "macos", target_os = "linux"),
        any(target_arch = "aarch64", target_arch = "x86_64"),
        target_pointer_width = "64"
    )) {
        return Err(Code::BackendUnavailable);
    }
    let graph = Graph::from_verified(program)?;

    let mut flags = settings::builder();
    for (name, value) in [
        ("opt_level", "speed"),
        ("preserve_frame_pointers", "true"),
        ("use_colocated_libcalls", "false"),
        ("is_pic", "false"),
    ] {
        flags
            .set(name, value)
            .map_err(|_| Code::BackendUnavailable)?;
    }
    let isa = cranelift_native::builder()
        .map_err(|_| Code::BackendUnavailable)?
        .finish(settings::Flags::new(flags))
        .map_err(|_| Code::BackendUnavailable)?;
    if isa.pointer_type() != I64 {
        return Err(Code::BackendUnavailable);
    }
    let mut owner = Owner::new(JITModule::new(JITBuilder::with_isa(
        isa,
        default_libcall_names(),
    )))?;
    let module = owner.module.as_mut().ok_or(Code::BackendUnavailable)?;
    let mut context = module.make_context();
    let mut signature = module.make_signature();
    signature.params.extend([AbiParam::new(I64); 6]);
    signature.returns.push(AbiParam::new(I32));
    let function = module
        .declare_function("verified_scalar_entry", Linkage::Local, &signature)
        .map_err(|_| Code::BackendUnavailable)?;
    context.func.signature = signature;
    context.func.name = UserFuncName::user(0, function.as_u32());
    {
        let mut frontend = FunctionBuilderContext::new();
        let mut builder = FunctionBuilder::new(&mut context.func, &mut frontend);
        lower::lower(&mut builder, &graph, program.inputs().len())?;
        builder.seal_all_blocks();
        builder.finalize(module.target_config());
    }
    context
        .verify(module.isa())
        .map_err(|_| Code::BackendUnavailable)?;
    let machine = context
        .compile(module.isa(), &mut ControlPlane::default())
        .map_err(|_| Code::BackendUnavailable)?;
    let code_bytes = machine.code_buffer().len();
    let frame = machine
        .buffer
        .frame_layout()
        .ok_or(Code::BackendUnsupported)?;
    let native_stack_bytes = frame.frame_to_fp_offset as usize + FRAME_ABI_OVERHEAD;
    // Every guest call was inlined. Reject any machine call or relocation,
    // including a compiler-inserted helper or platform symbol.
    if code_bytes == 0
        || code_bytes > MAX_CODE_BYTES
        || native_stack_bytes > MAX_NATIVE_FRAME_BYTES
        || machine.buffer.call_sites().next().is_some()
        || !machine.buffer.relocs().is_empty()
    {
        return Err(Code::BackendUnsupported);
    }
    let alignment = u64::from(module.isa().function_alignment().minimum);
    module
        .define_function_bytes(function, alignment, machine.code_buffer(), &[])
        .map_err(|_| Code::BackendUnavailable)?;
    module
        .finalize_definitions()
        .map_err(|_| Code::BackendUnavailable)?;
    let pointer = module.get_finalized_function(function);
    if pointer.is_null() {
        return Err(Code::BackendUnavailable);
    }
    // The only declared function has the system C ABI verified above, with
    // three native 64-bit pointers, three u64s and a u32 result.
    let entry = unsafe { std::mem::transmute::<*const u8, Entry>(pointer) };
    Ok(Compiled {
        _owner: owner,
        entry,
        inputs: program.inputs().to_vec(),
        outputs: program.outputs().to_vec(),
        locations: graph.steps.iter().map(|step| step.location).collect(),
        code_bytes,
        native_stack_bytes,
    })
}

impl Compiled {
    pub fn code_bytes(&self) -> usize {
        self.code_bytes
    }

    /// Conservative stack allowance for the generated function alone.
    pub fn native_stack_bytes(&self) -> usize {
        self.native_stack_bytes
    }

    /// Run the code on a host thread provisioned for native execution.
    ///
    /// The embedding thread needs space for this Rust wrapper and the bounded
    /// generated frame. A 64 KiB worker stack is sufficient for the tested
    /// harness. The native backend runs without guest I/O or callbacks.
    pub fn run(&self, inputs: &[Value], limits: Limits) -> Result<Report, RuntimeError> {
        let failure = |code, location: Location, remaining| RuntimeError {
            code,
            span: location.span,
            word_version: location.version,
            source_id: location.source_id,
            output: String::new(),
            fuel_used: limits.fuel - remaining,
            fuel_remaining: remaining,
            effects: Effects::default(),
        };
        let default = Location::default();
        if !inputs
            .iter()
            .map(|value| value.ty())
            .eq(self.inputs.iter().copied())
        {
            return Err(failure(Code::TypeMismatch, default, limits.fuel));
        }
        let mut input_cells = [0; MAX_STACK];
        for (cell, value) in input_cells.iter_mut().zip(inputs) {
            *cell = match value {
                Value::I64(value) => *value,
                Value::Bool(value) => i64::from(*value),
                Value::BufI64(_) => return Err(failure(Code::TypeMismatch, default, limits.fuel)),
            };
        }
        let mut output_cells = [0; MAX_STACK];
        let mut state = [limits.fuel, 0];
        // The owned module remains live. All native memory accesses have fixed
        // offsets bounded by the verified signature and the two state cells.
        // The buffers are initialized, aligned, disjoint and live for the call.
        let status = unsafe {
            (self.entry)(
                input_cells.as_ptr(),
                output_cells.as_mut_ptr(),
                state.as_mut_ptr(),
                limits.fuel,
                limits.operand_stack as u64,
                limits.call_frames as u64,
            )
        };
        let [remaining, location] = state;
        if remaining > limits.fuel {
            return Err(failure(Code::BackendUnavailable, default, limits.fuel));
        }
        if status != 0 {
            let code = Fault::code(status)
                .ok_or_else(|| failure(Code::BackendUnavailable, default, remaining))?;
            let location = self
                .locations
                .get(location as usize)
                .copied()
                .ok_or_else(|| failure(Code::BackendUnavailable, default, remaining))?;
            return Err(failure(code, location, remaining));
        }
        let mut stack = Vec::new();
        stack
            .try_reserve_exact(self.outputs.len())
            .map_err(|_| failure(Code::EngineResourceLimit, default, remaining))?;
        for (kind, value) in self.outputs.iter().zip(output_cells) {
            stack.push(match (kind, value) {
                (Type::I64, value) => Value::I64(value),
                (Type::Bool, 0) => Value::Bool(false),
                (Type::Bool, 1) => Value::Bool(true),
                _ => return Err(failure(Code::BackendUnavailable, default, remaining)),
            });
        }
        Ok(Report {
            stack,
            output: String::new(),
            fuel_used: limits.fuel - remaining,
            fuel_remaining: remaining,
            engine: "cranelift",
            semantic_version: SEMANTIC_VERSION,
            fuel_model_version: FUEL_MODEL_VERSION,
            effects: Effects::default(),
        })
    }
}
