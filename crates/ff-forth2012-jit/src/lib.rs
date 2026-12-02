//! Cranelift regions for trusted Forth 2012 sessions.
#![deny(unsafe_op_in_unsafe_fn)]

mod flow;
mod interval;
mod lower;
mod reduction;
mod scan;

use cranelift_codegen::control::ControlPlane;
use cranelift_codegen::ir::{AbiParam, UserFuncName, types};
use cranelift_codegen::isa::OwnedTargetIsa;
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};
use cranelift_jit::{JITBuilder, JITModule};
use cranelift_module::{Linkage, Module, default_libcall_names};
use forthling::{
    Cell,
    native::{Backend, Code, Execution, Op, STEP_LIMIT},
};

const STACK_CELLS: usize = 64;
const GUEST_STACK_LIMIT: usize = 1 << 16;
const CODE_BYTES: usize = 128 << 10;
const FRAME_BYTES: usize = 4 << 10;

type Entry = unsafe extern "C" fn(*mut Cell, *mut u8, u64, *mut u64) -> u32;

/// A compiler for a trusted session on a supported 64-bit host.
pub struct Compiler(OwnedTargetIsa);

impl Compiler {
    pub fn new() -> Option<Self> {
        if !cfg!(all(
            any(target_os = "macos", target_os = "linux"),
            any(target_arch = "aarch64", target_arch = "x86_64"),
            target_pointer_width = "64",
            target_endian = "little"
        )) {
            return None;
        }
        let mut flags = settings::builder();
        for (name, value) in [
            ("opt_level", "speed"),
            ("preserve_frame_pointers", "true"),
            ("use_colocated_libcalls", "false"),
            ("is_pic", "false"),
        ] {
            flags.set(name, value).ok()?;
        }
        let isa = cranelift_native::builder()
            .ok()?
            .finish(settings::Flags::new(flags))
            .ok()?;
        (isa.pointer_type() == types::I64).then_some(Self(isa))
    }
}

struct Owner(Option<JITModule>);

impl Drop for Owner {
    fn drop(&mut self) {
        if let Some(module) = self.0.take() {
            // Entry stays private to the owner and dropping it excludes active calls.
            unsafe { module.free_memory() };
        }
    }
}

struct Compiled {
    _owner: Owner,
    // Native code may embed the address of this immutable allocation.
    _probe_costs: Option<Box<[u8]>>,
    entry: Entry,
    plan: flow::Plan,
    touches_memory: bool,
}

impl Backend for Compiler {
    fn compile(&mut self, code: &[Op]) -> Option<Box<dyn Code>> {
        let plan = flow::plan(code)?;
        let mut owner = Owner(Some(JITModule::new(JITBuilder::with_isa(
            self.0.clone(),
            default_libcall_names(),
        ))));
        let module = owner.0.as_mut()?;
        let mut signature = module.make_signature();
        signature.params.extend([AbiParam::new(types::I64); 4]);
        signature.returns.push(AbiParam::new(types::I32));
        let id = module
            .declare_function("standard_region", Linkage::Local, &signature)
            .ok()?;
        let mut context = module.make_context();
        context.func.signature = signature;
        context.func.name = UserFuncName::user(0, id.as_u32());
        let probe_costs = {
            let mut frontend = FunctionBuilderContext::new();
            let mut builder = FunctionBuilder::new(&mut context.func, &mut frontend);
            let probe_costs = lower::lower(&mut builder, code, &plan);
            builder.seal_all_blocks();
            builder.finalize(module.target_config());
            probe_costs
        };
        context.verify(module.isa()).ok()?;
        let machine = context
            .compile(module.isa(), &mut ControlPlane::default())
            .ok()?;
        let frame = machine.buffer.frame_layout()?.frame_to_fp_offset as usize;
        if machine.code_buffer().is_empty()
            || machine.code_buffer().len() > CODE_BYTES
            || frame > FRAME_BYTES
            || machine.buffer.call_sites().next().is_some()
            || !machine.buffer.relocs().is_empty()
        {
            return None;
        }
        let alignment = u64::from(module.isa().function_alignment().minimum);
        module
            .define_function_bytes(id, alignment, machine.code_buffer(), &[])
            .ok()?;
        module.finalize_definitions().ok()?;
        let pointer = module.get_finalized_function(id);
        if pointer.is_null() {
            return None;
        }
        // The owned function was finalized with the checked host C signature above.
        let entry = unsafe { std::mem::transmute::<*const u8, Entry>(pointer) };
        Some(Box::new(Compiled {
            _owner: owner,
            _probe_costs: probe_costs,
            entry,
            plan,
            touches_memory: code.iter().any(|op| {
                matches!(
                    op,
                    Op::Prim(
                        forthling::native::Primitive::Fetch | forthling::native::Primitive::Store
                    )
                )
            }),
        }))
    }
}

impl Code for Compiled {
    fn run(&self, stack: &mut Vec<Cell>, memory: &mut [u8]) -> Option<Execution> {
        let prefix = stack.len().checked_sub(self.plan.inputs)?;
        if prefix + self.plan.max_depth > GUEST_STACK_LIMIT {
            return None;
        }
        let last_cell = match memory.len().checked_sub(size_of::<Cell>()) {
            Some(offset) => offset,
            None if self.touches_memory => return None,
            None => 0,
        };
        let mut scratch = [0; STACK_CELLS];
        scratch[..self.plan.inputs].copy_from_slice(&stack[prefix..]);
        let mut saved = [[0; size_of::<Cell>()]; 8];
        for (&address, bytes) in self.plan.stores.iter().zip(&mut saved) {
            let end = address.checked_add(bytes.len())?;
            bytes.copy_from_slice(memory.get(address..end)?);
        }
        let mut telemetry = [0; 2];
        // The planner bounds the scratch slots and the lowering guards each guest
        // memory access. All pointers are live and disjoint for the call.
        let status = unsafe {
            (self.entry)(
                scratch.as_mut_ptr(),
                memory.as_mut_ptr(),
                last_cell as u64,
                telemetry.as_mut_ptr(),
            )
        };
        let [steps, peak] = telemetry;
        if status != 0 || steps > STEP_LIMIT + 4_096 || peak > self.plan.max_depth as u64 {
            for (&address, bytes) in self.plan.stores.iter().zip(saved) {
                memory[address..address + bytes.len()].copy_from_slice(&bytes);
            }
            return None;
        }
        stack.truncate(prefix);
        stack.extend_from_slice(&scratch[..self.plan.outputs]);
        Some(Execution {
            steps,
            peak: prefix + peak as usize,
        })
    }
}
