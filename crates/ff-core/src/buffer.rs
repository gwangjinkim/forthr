use crate::{Code, Limits, Type, Value};
use serde::{Serialize, Serializer};
use std::fmt;

/// A reference to an i64 buffer owned by one isolate.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Handle {
    owner: u64,
    slot: usize,
    generation: u64,
}

impl fmt::Debug for Handle {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Handle(<opaque>)")
    }
}

impl Serialize for Handle {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_unit()
    }
}

struct Slot {
    generation: u64,
    buffer: Option<Vec<i64>>,
    next_free: Option<usize>,
}

pub(crate) struct Arena {
    owner: u64,
    generation_limit: u64,
    slots: Vec<Slot>,
    free: Option<usize>,
    live_bytes: usize,
    live_objects: usize,
}

impl Arena {
    pub(crate) fn new(owner: u64) -> Self {
        Self::with_generation_limit(owner, u64::MAX)
    }

    fn with_generation_limit(owner: u64, generation_limit: u64) -> Self {
        Self {
            owner,
            generation_limit,
            slots: Vec::new(),
            free: None,
            live_bytes: 0,
            live_objects: 0,
        }
    }

    pub(crate) fn live_bytes(&self) -> usize {
        self.live_bytes
    }

    pub(crate) fn live_objects(&self) -> usize {
        self.live_objects
    }

    fn allocate(
        &mut self,
        raw_length: i64,
        limits: &Limits,
        fuel: &mut u64,
    ) -> Result<Handle, Code> {
        let work = u64::try_from(raw_length).map_err(|_| Code::OutOfBounds)?;
        let length = usize::try_from(work).map_err(|_| Code::IntegerOverflow)?;
        let bytes = length
            .checked_mul(size_of::<i64>())
            .ok_or(Code::IntegerOverflow)?;
        let live_bytes = self
            .live_bytes
            .checked_add(bytes)
            .ok_or(Code::IntegerOverflow)?;
        let live_objects = self
            .live_objects
            .checked_add(1)
            .ok_or(Code::IntegerOverflow)?;
        *fuel = fuel.checked_sub(work).ok_or(Code::FuelExhausted)?;
        if live_bytes > limits.heap_bytes
            || live_objects > limits.objects
            || (self.free.is_none() && self.slots.len() >= limits.objects)
        {
            return Err(Code::HeapLimit);
        }

        let mut buffer = Vec::new();
        buffer
            .try_reserve_exact(length)
            .map_err(|_| Code::EngineResourceLimit)?;
        buffer.resize(length, 0);

        let (slot, generation) = if let Some(index) = self.free {
            let slot = self.slots.get_mut(index).ok_or(Code::EngineResourceLimit)?;
            let generation = slot
                .generation
                .checked_add(1)
                .filter(|&generation| generation <= self.generation_limit)
                .ok_or(Code::EngineResourceLimit)?;
            self.free = slot.next_free.take();
            slot.generation = generation;
            slot.buffer = Some(buffer);
            (index, generation)
        } else {
            let index = self.slots.len();
            self.slots
                .try_reserve(1)
                .map_err(|_| Code::EngineResourceLimit)?;
            self.slots.push(Slot {
                generation: 1,
                buffer: Some(buffer),
                next_free: None,
            });
            (index, 1)
        };
        self.live_bytes = live_bytes;
        self.live_objects = live_objects;
        Ok(Handle {
            owner: self.owner,
            slot,
            generation,
        })
    }

    fn validate(&self, handle: Handle) -> Result<&Slot, Code> {
        if handle.owner != self.owner {
            return Err(Code::InvalidHandle);
        }
        let slot = self.slots.get(handle.slot).ok_or(Code::InvalidHandle)?;
        if slot.generation != handle.generation || slot.buffer.is_none() {
            return Err(Code::StaleHandle);
        }
        Ok(slot)
    }

    fn buffer(&self, handle: Handle) -> Result<&[i64], Code> {
        self.validate(handle)?
            .buffer
            .as_deref()
            .ok_or(Code::StaleHandle)
    }

    fn set(&mut self, handle: Handle, raw_index: i64, value: i64) -> Result<(), Code> {
        let length = self.buffer(handle)?.len();
        let index = index(raw_index, length)?;
        let cell = self
            .slots
            .get_mut(handle.slot)
            .and_then(|slot| slot.buffer.as_mut())
            .and_then(|buffer| buffer.get_mut(index))
            .ok_or(Code::EngineResourceLimit)?;
        *cell = value;
        Ok(())
    }

    fn free(&mut self, handle: Handle) -> Result<(), Code> {
        let bytes = self
            .buffer(handle)?
            .len()
            .checked_mul(size_of::<i64>())
            .ok_or(Code::IntegerOverflow)?;
        let live_bytes = self
            .live_bytes
            .checked_sub(bytes)
            .ok_or(Code::EngineResourceLimit)?;
        let live_objects = self
            .live_objects
            .checked_sub(1)
            .ok_or(Code::EngineResourceLimit)?;
        let slot = self
            .slots
            .get_mut(handle.slot)
            .ok_or(Code::EngineResourceLimit)?;
        slot.buffer = None;
        // Exhausted slots stay allocated in the table but never rejoin the free list.
        if slot.generation != self.generation_limit {
            slot.next_free = self.free;
            self.free = Some(handle.slot);
        }
        self.live_bytes = live_bytes;
        self.live_objects = live_objects;
        Ok(())
    }
}

fn index(raw_index: i64, length: usize) -> Result<usize, Code> {
    let index = usize::try_from(raw_index).map_err(|_| Code::OutOfBounds)?;
    if index >= length {
        return Err(Code::OutOfBounds);
    }
    Ok(index)
}

macro_rules! words {
    ($($variant:ident => $name:literal),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum BufferOp {
            $($variant),+
        }

        impl BufferOp {
            pub(crate) fn from_name(name: &str) -> Option<Self> {
                match name {
                    $($name => Some(Self::$variant),)+
                    _ => None,
                }
            }

            pub(crate) fn names() -> &'static [&'static str] {
                &[$($name),+]
            }
        }
    };
}

words! {
    New => "buf.new",
    Len => "buf.len",
    Get => "buf.get",
    Set => "buf.set",
    Free => "buf.free",
}

impl BufferOp {
    pub fn signature(self) -> (&'static [Type], &'static [Type]) {
        use Type::{BufI64, I64};
        match self {
            Self::New => (&[I64], &[BufI64]),
            Self::Len => (&[BufI64], &[I64]),
            Self::Get => (&[BufI64, I64], &[I64]),
            Self::Set => (&[BufI64, I64, I64], &[]),
            Self::Free => (&[BufI64], &[]),
        }
    }

    pub(crate) fn run(
        self,
        arena: &mut Arena,
        stack: &mut Vec<Value>,
        limits: &Limits,
        fuel: &mut u64,
    ) -> Result<(), Code> {
        let (inputs, _) = self.signature();
        let base = stack
            .len()
            .checked_sub(inputs.len())
            .ok_or(Code::StackUnderflow)?;
        use Value::{BufI64, I64};
        let result = match (self, &stack[base..]) {
            (Self::New, [I64(length)]) => Some(BufI64(arena.allocate(*length, limits, fuel)?)),
            (Self::Len, [BufI64(handle)]) => {
                let length = arena.buffer(*handle)?.len();
                Some(I64(
                    i64::try_from(length).map_err(|_| Code::IntegerOverflow)?
                ))
            }
            (Self::Get, [BufI64(handle), I64(raw_index)]) => {
                let buffer = arena.buffer(*handle)?;
                let index = index(*raw_index, buffer.len())?;
                let value = buffer.get(index).ok_or(Code::EngineResourceLimit)?;
                Some(I64(*value))
            }
            (Self::Set, [BufI64(handle), I64(index), I64(value)]) => {
                arena.set(*handle, *index, *value)?;
                None
            }
            (Self::Free, [BufI64(handle)]) => {
                arena.free(*handle)?;
                None
            }
            _ => return Err(Code::TypeMismatch),
        };

        // Every buffer operation consumes at least as many stack values as it produces.
        stack.truncate(base);
        stack.extend(result);
        Ok(())
    }
}

/// Per-invocation arena for private numeric handles in the Wasm backend.
///
/// The numeric encoding has meaning only within the invocation that produced it.
/// Backends must never accept these tokens from public inputs or persist them.
pub struct PortableBuffers {
    arena: Arena,
    operands: Vec<Value>,
}

impl PortableBuffers {
    pub const MAX_OBJECTS: usize = 1 << 16;
    pub const MAX_BYTES: usize = 64 * 1024 * 1024;
    const SLOT_BITS: u32 = 16;
    const SLOT_MASK: u64 = (1 << Self::SLOT_BITS) - 1;
    const GENERATION_LIMIT: u64 = u64::MAX >> Self::SLOT_BITS;

    pub fn new() -> Self {
        Self {
            arena: Arena::with_generation_limit(0, Self::GENERATION_LIMIT),
            operands: Vec::new(),
        }
    }

    pub fn live_bytes(&self) -> usize {
        self.arena.live_bytes()
    }

    pub fn live_objects(&self) -> usize {
        self.arena.live_objects()
    }

    /// Run the shared buffer contract with ABI scalars from the current module.
    ///
    /// The verified projection supplies operand types. This boundary independently
    /// checks argument count, token validity, liveness, size, bounds, and dynamic fuel.
    pub fn run(
        &mut self,
        operation: BufferOp,
        raw: &[i64],
        limits: &Limits,
        fuel: &mut u64,
    ) -> Result<Option<i64>, Code> {
        if limits.objects > Self::MAX_OBJECTS || limits.heap_bytes > Self::MAX_BYTES {
            return Err(Code::BackendUnsupported);
        }
        let (inputs, _) = operation.signature();
        if raw.len() != inputs.len() {
            return Err(Code::TypeMismatch);
        }
        self.operands.clear();
        self.operands
            .try_reserve_exact(raw.len())
            .map_err(|_| Code::EngineResourceLimit)?;
        for (&bits, &ty) in raw.iter().zip(inputs) {
            let value = match ty {
                Type::I64 => Value::I64(bits),
                Type::BufI64 => Value::BufI64(Self::decode(bits)?),
                Type::Bool => return Err(Code::TypeMismatch),
            };
            self.operands.push(value);
        }
        operation.run(&mut self.arena, &mut self.operands, limits, fuel)?;
        self.operands.pop().map(Self::encode).transpose()
    }

    fn decode(raw: i64) -> Result<Handle, Code> {
        let bits = raw as u64;
        let generation = bits >> Self::SLOT_BITS;
        if generation == 0 {
            return Err(Code::InvalidHandle);
        }
        Ok(Handle {
            owner: 0,
            slot: (bits & Self::SLOT_MASK) as usize,
            generation,
        })
    }

    fn encode(value: Value) -> Result<i64, Code> {
        match value {
            Value::I64(integer) => Ok(integer),
            Value::BufI64(handle)
                if handle.slot < Self::MAX_OBJECTS
                    && handle.generation <= Self::GENERATION_LIMIT =>
            {
                Ok(((handle.generation << Self::SLOT_BITS) | handle.slot as u64) as i64)
            }
            _ => Err(Code::EngineResourceLimit),
        }
    }
}

impl Default for PortableBuffers {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn freed_aliases_never_follow_slot_reuse() {
        let mut arena = Arena::new(1);
        let mut fuel = 5;
        let limits = Limits {
            objects: 1,
            ..Limits::default()
        };
        let old = arena.allocate(1, &limits, &mut fuel).unwrap();
        assert_eq!(arena.buffer(old).unwrap(), &[0]);

        arena.free(old).unwrap();
        assert_eq!(arena.free(old), Err(Code::StaleHandle));
        assert_eq!((arena.live_bytes(), arena.live_objects()), (0, 0));
        let new = arena.allocate(1, &limits, &mut fuel).unwrap();
        assert_eq!(old.slot, new.slot);
        assert_ne!(old, new);
        assert_eq!(arena.buffer(old), Err(Code::StaleHandle));
        assert_eq!(arena.buffer(new).unwrap(), &[0]);
    }

    #[test]
    fn maximum_generation_retires_the_slot() {
        let mut arena = Arena::new(1);
        let mut fuel = 3;
        let limits = Limits {
            objects: 1,
            ..Limits::default()
        };
        let first = arena.allocate(1, &limits, &mut fuel).unwrap();
        arena.free(first).unwrap();
        arena.slots[first.slot].generation = u64::MAX - 1;
        let last = arena.allocate(1, &limits, &mut fuel).unwrap();
        assert_eq!(last.generation, u64::MAX);
        arena.free(last).unwrap();
        assert_eq!(arena.buffer(last), Err(Code::StaleHandle));
        assert_eq!(arena.allocate(1, &limits, &mut fuel), Err(Code::HeapLimit));
        assert_eq!((arena.live_bytes(), arena.live_objects()), (0, 0));
    }

    #[test]
    fn ownership_and_liveness_are_checked_before_indices_or_mutation() {
        let mut arena = Arena::new(1);
        let mut other = Arena::new(2);
        let mut fuel = 5;
        let limits = Limits::default();
        let handle = arena.allocate(1, &limits, &mut fuel).unwrap();
        let coincident = other.allocate(1, &limits, &mut fuel).unwrap();
        assert_eq!(other.set(handle, -1, 7), Err(Code::InvalidHandle));
        assert_eq!(other.buffer(coincident).unwrap(), &[0]);
        assert_eq!(arena.set(handle, -1, 7), Err(Code::OutOfBounds));
        assert_eq!(arena.set(handle, 1, 7), Err(Code::OutOfBounds));
        assert_eq!(arena.buffer(handle).unwrap(), &[0]);

        arena.set(handle, 0, 7).unwrap();
        assert_eq!(arena.buffer(handle).unwrap(), &[7]);
        arena.free(handle).unwrap();
        assert_eq!(arena.set(handle, -1, 7), Err(Code::StaleHandle));
    }

    #[test]
    fn allocation_precedence_and_failed_bookkeeping() {
        let mut arena = Arena::new(1);
        let mut fuel = 1;
        let limits = Limits {
            heap_bytes: 0,
            ..Limits::default()
        };
        assert_eq!(
            arena.allocate(-1, &limits, &mut fuel),
            Err(Code::OutOfBounds)
        );
        assert_eq!(
            arena.allocate(i64::MAX, &limits, &mut fuel),
            Err(Code::IntegerOverflow)
        );
        assert_eq!(
            arena.allocate(2, &limits, &mut fuel),
            Err(Code::FuelExhausted)
        );
        assert_eq!(fuel, 1);

        let mut stack = vec![Value::I64(1)];
        assert_eq!(
            BufferOp::New.run(&mut arena, &mut stack, &limits, &mut fuel),
            Err(Code::HeapLimit)
        );
        assert_eq!(fuel, 0);
        assert_eq!(stack, [Value::I64(1)]);
        assert_eq!((arena.live_bytes(), arena.live_objects()), (0, 0));
        assert!(arena.slots.is_empty());
    }

    #[test]
    fn portable_abi_rejects_untyped_invalid_and_expired_tokens() {
        let mut buffers = PortableBuffers::new();
        let limits = Limits {
            objects: 1,
            ..Limits::default()
        };
        let mut fuel = 8;
        assert_eq!(
            buffers.run(BufferOp::Len, &[], &limits, &mut fuel),
            Err(Code::TypeMismatch)
        );
        assert_eq!(
            buffers.run(BufferOp::Get, &[0, -1], &limits, &mut fuel),
            Err(Code::InvalidHandle)
        );
        assert_eq!(fuel, 8);
        let first = buffers
            .run(BufferOp::New, &[1], &limits, &mut fuel)
            .unwrap()
            .unwrap();
        buffers
            .run(BufferOp::Free, &[first], &limits, &mut fuel)
            .unwrap();
        // Leave one generation available in this slot, then prove its encoding is
        // retired rather than colliding with older references when freed.
        buffers.arena.slots[0].generation = PortableBuffers::GENERATION_LIMIT - 1;
        let last = buffers
            .run(BufferOp::New, &[1], &limits, &mut fuel)
            .unwrap()
            .unwrap();
        assert_eq!(
            buffers.run(BufferOp::Len, &[first], &limits, &mut fuel),
            Err(Code::StaleHandle)
        );
        assert_eq!(
            buffers.run(BufferOp::Len, &[last], &limits, &mut fuel),
            Ok(Some(1))
        );
        buffers
            .run(BufferOp::Free, &[last], &limits, &mut fuel)
            .unwrap();
        assert_eq!(
            buffers.run(BufferOp::New, &[1], &limits, &mut fuel),
            Err(Code::HeapLimit)
        );
        assert_eq!(fuel, 5);
        assert_eq!(buffers.live_objects(), 0);
    }
}
