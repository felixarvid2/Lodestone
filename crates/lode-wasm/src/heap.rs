//! Structs, arrays and exceptions, and the operations on them.
//!
//! A reference is a number. In its two low bits it says what it is to: 0 an object of the
//! [`Heap`], 1 an `i31`, whose bits are above these, and 2 something of the host. Null is 0.
//! (References to functions are numbers of their own, as no other can be where one is.)
//!
//! Objects are freed when a [`Store`](crate::Store) has many: those stay that a register, a table,
//! a global, a segment, a [`Pin`] or another object that stays may refer to. A register does not
//! say what it holds, so a number that looks like a reference counts as one.
use std::rc::Rc;

use crate::{
    Trap,
    store::{Func, Instance},
    types::{HeapType, RefType, Storage, Types, ValType},
};

/// Objects are looked through when they take this many bytes, or twice what was left the last time.
const LEAST: usize = 16 << 20;
/// The bytes all objects may take.
const MOST: usize = 1 << 29;
/// What an object counts for beside its data.
const OVERHEAD: usize = 64;

/// The reference to something the host knows as `id`.
pub const fn host_ref(id: u32) -> u64 {
    (id as u64) << 2 | 2
}

/// The reference to a small integer, of which 31 bits stay.
pub const fn i31_ref(value: i32) -> u64 {
    (value.cast_unsigned() as u64 & 0x7fff_ffff) << 2 | 1
}

/// What a reference that is no function's is to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reference {
    Null,
    I31(i32),
    Host(u32),
    Object,
}

impl Reference {
    pub fn of(value: u64) -> Self {
        match value & 3 {
            _ if value == 0 => Self::Null,
            0 => Self::Object,
            1 => Self::I31(i31(value, true).cast_signed()),
            _ => Self::Host((value >> 2) as u32),
        }
    }
}

fn i31(value: u64, signed: bool) -> u32 {
    let bits = (value >> 2) as u32;
    if signed {
        ((bits << 1).cast_signed() >> 1).cast_unsigned()
    } else {
        bits
    }
}

/// Keeps an object while it exists.
#[derive(Clone, Debug)]
pub struct Pin(#[expect(dead_code)] Rc<()>);

#[derive(Debug)]
pub(crate) enum Data {
    /// A register for each field, two for a vector.
    Struct(Box<[u64]>),
    /// The elements side by side, and the size of one.
    Array(Box<[u8]>, usize),
    /// An exception, whose type is the number of its tag.
    Exception(Box<[u64]>),
}

impl Data {
    fn size(&self) -> usize {
        OVERHEAD
            + match self {
                Self::Struct(slots) | Self::Exception(slots) => slots.len() * 8,
                Self::Array(bytes, _) => bytes.len(),
            }
    }
}

#[derive(Debug)]
struct Object {
    ty: u32,
    data: Data,
    kept: bool,
}

#[derive(Debug)]
pub(crate) struct Heap {
    objects: Vec<Option<Object>>,
    free: Vec<u32>,
    used: usize,
    limit: usize,
    pins: Vec<(u64, Rc<()>)>,
}

impl Default for Heap {
    fn default() -> Self {
        Self {
            objects: Vec::new(),
            free: Vec::new(),
            used: 0,
            limit: LEAST,
            pins: Vec::new(),
        }
    }
}

impl Heap {
    /// Whether it is time for [`Self::collect`].
    #[inline]
    pub(crate) fn is_full(&self) -> bool {
        self.used > self.limit
    }

    pub(crate) fn add(&mut self, ty: u32, data: Data) -> Result<u64, Trap> {
        let used = self.used + data.size();
        if used > MOST {
            // So that whoever can collects now.
            self.limit = 0;
            return Err(Trap::OutOfMemory);
        }
        self.used = used;
        let object = Some(Object {
            ty,
            data,
            kept: false,
        });
        let index = match self.free.pop() {
            Some(index) => {
                self.objects[index as usize] = object;
                index
            }
            None => {
                self.objects.push(object);
                self.objects.len() as u32 - 1
            }
        };
        Ok((u64::from(index) + 1) << 2)
    }

    /// Whether an array of `n` elements of `size` bytes can be made.
    fn array_bytes(&self, n: u64, size: usize) -> Result<usize, Trap> {
        usize::try_from(n)
            .ok()
            .and_then(|n| n.checked_mul(size))
            .filter(|bytes| *bytes <= MOST)
            .ok_or(Trap::OutOfMemory)
    }

    fn index(value: u64) -> Option<usize> {
        (value & 3 == 0)
            .then_some((value >> 2) as usize)?
            .checked_sub(1)
    }

    fn get(&self, value: u64) -> Option<&Object> {
        self.objects.get(Self::index(value)?)?.as_ref()
    }

    fn get_mut(&mut self, value: u64) -> Option<&mut Object> {
        self.objects.get_mut(Self::index(value)?)?.as_mut()
    }

    fn slots(&mut self, value: u64) -> Result<&mut [u64], Trap> {
        match self.get_mut(value).map(|o| &mut o.data) {
            Some(Data::Struct(slots)) => Ok(slots),
            _ => Err(Trap::NullStruct),
        }
    }

    pub(crate) fn array(&mut self, value: u64) -> Result<(&mut [u8], usize), Trap> {
        match self.get_mut(value).map(|o| &mut o.data) {
            Some(Data::Array(bytes, size)) => Ok((bytes, *size)),
            _ => Err(Trap::NullArray),
        }
    }

    /// An exception's tag and values.
    pub(crate) fn exception(&self, value: u64) -> Option<(u32, &[u64])> {
        let object = self.get(value)?;
        match &object.data {
            Data::Exception(values) => Some((object.ty, values)),
            _ => None,
        }
    }

    pub(crate) fn pin(&mut self, value: u64) -> Pin {
        let pin = Rc::new(());
        self.pins.push((value, pin.clone()));
        Pin(pin)
    }

    /// The references to something of the host in all objects.
    pub(crate) fn host_refs(&self) -> impl Iterator<Item = u64> + '_ {
        self.objects.iter().flatten().flat_map(|object| {
            let (slots, bytes): (&[u64], &[u8]) = match &object.data {
                Data::Struct(slots) | Data::Exception(slots) => (slots, &[]),
                Data::Array(bytes, 8) => (&[], bytes),
                Data::Array(..) => (&[], &[]),
            };
            slots.iter().copied().chain(words(bytes))
        })
    }

    /// Frees the objects that neither `roots` nor a pin leads to.
    #[cold]
    pub(crate) fn collect(&mut self, types: &Types, roots: impl Iterator<Item = u64>) {
        self.pins.retain(|(_, pin)| Rc::strong_count(pin) > 1);
        let mut todo = Vec::new();
        let pins = std::mem::take(&mut self.pins);
        for value in roots.chain(pins.iter().map(|(value, _)| *value)) {
            self.keep(value, &mut todo);
        }
        self.pins = pins;
        while let Some(index) = todo.pop() {
            // Out of its place while what it refers to is marked.
            let Some(object) = self.objects[index].take() else {
                continue;
            };
            match &object.data {
                Data::Struct(slots) | Data::Exception(slots) => {
                    slots.iter().for_each(|v| self.keep(*v, &mut todo));
                }
                Data::Array(bytes, _) if types.get(object.ty).element().storage.is_ref() => {
                    words(bytes).for_each(|v| self.keep(v, &mut todo));
                }
                Data::Array(..) => {}
            }
            self.objects[index] = Some(object);
        }
        self.used = 0;
        self.free.clear();
        for (index, place) in self.objects.iter_mut().enumerate() {
            match place {
                Some(object) if object.kept => {
                    object.kept = false;
                    self.used += object.data.size();
                }
                _ => {
                    *place = None;
                    self.free.push(index as u32);
                }
            }
        }
        self.limit = (2 * self.used).clamp(LEAST, MOST / 8 * 7);
    }

    fn keep(&mut self, value: u64, todo: &mut Vec<usize>) {
        if let Some(object) = self.get_mut(value)
            && !object.kept
        {
            object.kept = true;
            todo.extend(Self::index(value));
        }
    }
}

fn words(bytes: &[u8]) -> impl Iterator<Item = u64> + '_ {
    let (words, _) = bytes.as_chunks();
    words.iter().map(|word| u64::from_le_bytes(*word))
}

/// An operation on references, which works on some registers side by side: its operands in order,
/// and in their place the result. Types and segments are by their number in the module.
#[derive(Clone, Copy, Debug)]
pub(crate) enum HeapOp {
    StructNew {
        ty: u32,
    },
    StructNewDefault {
        ty: u32,
    },
    /// `slot` is the field's first register among those of the struct.
    StructGet {
        slot: u32,
        vector: bool,
        narrow: Narrow,
    },
    StructSet {
        slot: u32,
        vector: bool,
        mask: u32,
    },
    ArrayNew {
        ty: u32,
    },
    ArrayNewDefault {
        ty: u32,
    },
    ArrayNewFixed {
        ty: u32,
        n: u32,
    },
    ArrayNewData {
        ty: u32,
        data: u32,
    },
    ArrayNewElem {
        ty: u32,
        elem: u32,
    },
    ArrayGet {
        narrow: Narrow,
    },
    ArraySet,
    ArrayLen,
    ArrayFill {
        vector: bool,
    },
    ArrayCopy,
    ArrayInitData {
        data: u32,
    },
    ArrayInitElem {
        elem: u32,
    },
    RefI31,
    I31Get {
        signed: bool,
    },
    Cast {
        to: RefType,
    },
}

/// How an `i8` or `i16` becomes an `i32`; an unsigned one is as it is kept.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Narrow {
    No,
    I8,
    I16,
}

impl Narrow {
    pub(crate) fn of(storage: Storage, signed: bool) -> Self {
        match storage {
            Storage::I8 if signed => Self::I8,
            Storage::I16 if signed => Self::I16,
            _ => Self::No,
        }
    }

    fn extend(self, value: u64) -> u64 {
        let value = match self {
            Self::No => return value,
            Self::I8 => i32::from(value as i8),
            Self::I16 => i32::from(value as i16),
        };
        u64::from(value.cast_unsigned())
    }
}

/// The bits of a value that a field of this kind keeps, of the low 32.
pub(crate) fn mask(storage: Storage) -> u32 {
    match storage {
        Storage::I8 => 0xff,
        Storage::I16 => 0xffff,
        Storage::Value(_) => u32::MAX,
    }
}

/// What the operations look at.
pub(crate) struct Env<'a> {
    pub types: &'a Types,
    pub funcs: &'a [Func],
    /// The numbers of the module's types.
    pub ids: &'a [u32],
    /// For the segments, which a constant expression has none of.
    pub instance: Option<&'a Instance>,
}

fn read(bytes: &[u8], size: usize, i: usize, r: &mut [u64]) {
    let mut value = [0; 16];
    value[..size].copy_from_slice(&bytes[i * size..(i + 1) * size]);
    let value = u128::from_le_bytes(value);
    r[0] = value as u64;
    if size == 16 {
        r[1] = (value >> 64) as u64;
    }
}

fn write(bytes: &mut [u8], size: usize, i: usize, r: &[u64]) {
    let high = if size == 16 { r[1] } else { 0 };
    let value = (u128::from(r[0]) | u128::from(high) << 64).to_le_bytes();
    bytes[i * size..(i + 1) * size].copy_from_slice(&value[..size]);
}

/// `n` elements from `at`, as bytes.
fn range(
    len: usize,
    size: usize,
    at: u64,
    n: u64,
    trap: Trap,
) -> Result<std::ops::Range<usize>, Trap> {
    let end = at
        .checked_add(n)
        .and_then(|end| end.checked_mul(size as u64));
    match end {
        Some(end) if end <= len as u64 => Ok(at as usize * size..end as usize),
        _ => Err(trap),
    }
}

impl Env<'_> {
    fn data(&self, index: u32) -> &[u8] {
        let Some(instance) = self.instance else {
            return &[];
        };
        if instance.dropped_data.borrow()[index as usize] {
            return &[];
        }
        &instance.module.bytes[instance.module.data[index as usize].bytes.clone()]
    }

    /// The elements of a segment as the bytes of an array.
    fn elem(&self, index: u32, at: u64, n: u64) -> Result<Vec<u8>, Trap> {
        let instance = self.instance.ok_or(Trap::TableOutOfBounds)?;
        let elements = instance.elements.borrow();
        let elements = &elements[index as usize];
        let range = range(elements.len(), 1, at, n, Trap::TableOutOfBounds)?;
        let words = elements[range].iter();
        Ok(words.flat_map(|word| word.to_le_bytes()).collect())
    }

    /// Whether a reference is of a type of the store, which is one of the same family.
    pub(crate) fn is(&self, heap: &Heap, value: u64, ty: RefType) -> bool {
        use HeapType as H;
        if value == 0 {
            return ty.nullable;
        }
        match ty.heap {
            H::Func | H::Extern | H::Any | H::Exn => true,
            H::NoFunc | H::NoExtern | H::None | H::NoExn => false,
            H::Defined(id) if self.types.is_func(id) => {
                let index = (value as usize).wrapping_sub(1);
                self.funcs
                    .get(index)
                    .is_some_and(|f| self.types.is_sub(f.ty, id))
            }
            _ => match Reference::of(value) {
                Reference::I31(_) => matches!(ty.heap, H::I31 | H::Eq),
                Reference::Object => heap.get(value).is_some_and(|object| match ty.heap {
                    H::Eq => true,
                    H::Struct => matches!(object.data, Data::Struct(_)),
                    H::Array => matches!(object.data, Data::Array(..)),
                    H::Defined(id) => self.types.is_sub(object.ty, id),
                    _ => false,
                }),
                _ => false,
            },
        }
    }
}

impl HeapOp {
    /// Does it, and gives the work it was, of which a jump is 1.
    #[inline(never)]
    pub(crate) fn run(self, env: &Env<'_>, heap: &mut Heap, r: &mut [u64]) -> Result<u32, Trap> {
        let mut work = 1;
        let mut count = |bytes: usize| work += (bytes / 1024) as u32;
        let array = |heap: &mut Heap, ty: u32, bytes: Vec<u8>| {
            let ty = env.ids[ty as usize];
            let size = env.types.get(ty).element().storage.size();
            heap.add(ty, Data::Array(bytes.into(), size))
        };
        let size_of = |ty: u32| env.types.get(env.ids[ty as usize]).element().storage.size();
        match self {
            Self::StructNew { ty } => {
                let ty = env.ids[ty as usize];
                let mut slots = Vec::new();
                for field in env.types.get(ty).fields() {
                    let value = r[slots.len()];
                    match field.storage {
                        Storage::Value(ty) => {
                            slots.push(value);
                            if ty == ValType::V128 {
                                slots.push(r[slots.len()]);
                            }
                        }
                        narrow => slots.push(value & u64::from(mask(narrow))),
                    }
                }
                r[0] = heap.add(ty, Data::Struct(slots.into()))?;
            }
            Self::StructNewDefault { ty } => {
                let ty = env.ids[ty as usize];
                let fields = env.types.get(ty).fields();
                let n = fields.iter().map(|f| f.storage.slots()).sum();
                r[0] = heap.add(ty, Data::Struct(vec![0; n].into()))?;
            }
            Self::StructGet {
                slot,
                vector,
                narrow,
            } => {
                let slot = slot as usize;
                let slots = heap.slots(r[0])?;
                r[0] = narrow.extend(slots[slot]);
                if vector {
                    r[1] = slots[slot + 1];
                }
            }
            Self::StructSet { slot, vector, mask } => {
                let slot = slot as usize;
                let slots = heap.slots(r[0])?;
                slots[slot] = r[1] & (u64::from(mask) | !u64::from(u32::MAX));
                if vector {
                    slots[slot + 1] = r[2];
                }
            }
            Self::ArrayNew { ty } => {
                let size = size_of(ty);
                let vector = usize::from(size == 16);
                let bytes = heap.array_bytes(r[1 + vector], size)?;
                count(bytes);
                let mut all = vec![0; bytes];
                if r[0] != 0 || vector == 1 {
                    for i in 0..bytes / size {
                        write(&mut all, size, i, r);
                    }
                }
                r[0] = array(heap, ty, all)?;
            }
            Self::ArrayNewDefault { ty } => {
                let bytes = heap.array_bytes(r[0], size_of(ty))?;
                count(bytes);
                r[0] = array(heap, ty, vec![0; bytes])?;
            }
            Self::ArrayNewFixed { ty, n } => {
                let size = size_of(ty);
                let bytes = heap.array_bytes(n.into(), size)?;
                let mut all = vec![0; bytes];
                let step = if size == 16 { 2 } else { 1 };
                for i in 0..n as usize {
                    write(&mut all, size, i, &r[i * step..]);
                }
                r[0] = array(heap, ty, all)?;
            }
            Self::ArrayNewData { ty, data } => {
                let (at, n, size) = (r[0], r[1], size_of(ty));
                let bytes = usize::try_from(n).ok().and_then(|n| n.checked_mul(size));
                let bytes = bytes.ok_or(Trap::MemoryOutOfBounds)? as u64;
                let data = env.data(data);
                let range = range(data.len(), 1, at, bytes, Trap::MemoryOutOfBounds)?;
                count(range.len());
                r[0] = array(heap, ty, data[range].to_vec())?;
            }
            Self::ArrayNewElem { ty, elem } => {
                let bytes = env.elem(elem, r[0], r[1])?;
                count(bytes.len());
                r[0] = array(heap, ty, bytes)?;
            }
            Self::ArrayGet { narrow } => {
                let (bytes, size) = heap.array(r[0])?;
                let range = range(bytes.len(), size, r[1], 1, Trap::ArrayOutOfBounds)?;
                read(bytes, size, range.start / size, r);
                r[0] = narrow.extend(r[0]);
            }
            Self::ArraySet => {
                let (bytes, size) = heap.array(r[0])?;
                let range = range(bytes.len(), size, r[1], 1, Trap::ArrayOutOfBounds)?;
                write(bytes, size, range.start / size, &r[2..]);
            }
            Self::ArrayLen => {
                let (bytes, size) = heap.array(r[0])?;
                r[0] = (bytes.len() / size) as u64;
            }
            Self::ArrayFill { vector } => {
                let (bytes, size) = heap.array(r[0])?;
                let n = r[3 + usize::from(vector)];
                let range = range(bytes.len(), size, r[1], n, Trap::ArrayOutOfBounds)?;
                count(range.len());
                for i in range.start / size..range.end / size {
                    write(bytes, size, i, &r[2..]);
                }
            }
            Self::ArrayCopy => {
                let (to, to_at, from, from_at, n) = (r[0], r[1], r[2], r[3], r[4]);
                let (bytes, size) = heap.array(to)?;
                let target = range(bytes.len(), size, to_at, n, Trap::ArrayOutOfBounds);
                let (bytes, size) = heap.array(from)?;
                let target = target?;
                let source = range(bytes.len(), size, from_at, n, Trap::ArrayOutOfBounds)?;
                count(source.len());
                if to == from {
                    bytes.copy_within(source, target.start);
                } else {
                    let copy = bytes[source].to_vec();
                    heap.array(to)?.0[target].copy_from_slice(&copy);
                }
            }
            Self::ArrayInitData { data } => {
                let (at, from, n) = (r[1], r[2], r[3]);
                let (bytes, size) = heap.array(r[0])?;
                let target = range(bytes.len(), size, at, n, Trap::ArrayOutOfBounds)?;
                let data = env.data(data);
                let length = target.len() as u64;
                let source = range(data.len(), 1, from, length, Trap::MemoryOutOfBounds)?;
                count(source.len());
                bytes[target].copy_from_slice(&data[source]);
            }
            Self::ArrayInitElem { elem } => {
                let (at, from, n) = (r[1], r[2], r[3]);
                let (bytes, size) = heap.array(r[0])?;
                let target = range(bytes.len(), size, at, n, Trap::ArrayOutOfBounds)?;
                count(target.len());
                bytes[target].copy_from_slice(&env.elem(elem, from, n)?);
            }
            Self::RefI31 => r[0] = i31_ref(r[0] as i32),
            Self::I31Get { signed } => {
                if r[0] == 0 {
                    return Err(Trap::NullI31);
                }
                r[0] = i31(r[0], signed).into();
            }
            Self::Cast { to } => {
                if !env.is(heap, r[0], to.resolve(env.ids)) {
                    return Err(Trap::CastFailure);
                }
            }
        }
        Ok(work)
    }

    /// Whether it makes an object.
    pub(crate) fn allocates(self) -> bool {
        matches!(
            self,
            Self::StructNew { .. }
                | Self::StructNewDefault { .. }
                | Self::ArrayNew { .. }
                | Self::ArrayNewDefault { .. }
                | Self::ArrayNewFixed { .. }
                | Self::ArrayNewData { .. }
                | Self::ArrayNewElem { .. }
        )
    }
}
