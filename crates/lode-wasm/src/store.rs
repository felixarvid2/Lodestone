//! What instances are made of, by index.
use std::{cell::RefCell, collections::HashMap, fmt, sync::Arc};

use crate::{
    Trap,
    module::{Const, ExternType, FuncType, GlobalType, Limits, Module, TableType, Target, ValType},
};

/// The size of a page of memory.
pub const PAGE: usize = 1 << 16;
/// Elements a table may have.
const MAX_TABLE: u64 = 10_000_000;
/// Functions, memories, tables, globals and instances a store may hold of each.
const MAX_ENTITIES: usize = 10_000_000;

/// The embedder, while a function runs.
pub trait Host {
    /// Calls the function the host knows as `id`. `values` holds the arguments, and has room for
    /// the results, which go in the same places.
    fn call(&mut self, store: &mut Store, id: u32, values: &mut [u64]) -> Result<(), Trap>;

    /// Asked now and then while code runs; `true` stops it.
    fn poll(&mut self) -> bool {
        false
    }
}

/// Something an instance imports or exports, as its index in the [`Store`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Extern {
    Func(u32),
    Table(u32),
    Memory(u32),
    Global(u32),
}

/// Why a module could not be instantiated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstantiateError {
    /// An import is missing or of another type.
    Link(String),
    /// A segment does not fit, or there is no memory.
    Trap(Trap),
    /// Too much is asked for.
    Limit,
}

impl fmt::Display for InstantiateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Link(what) => f.write_str(what),
            Self::Trap(trap) => trap.fmt(f),
            Self::Limit => f.write_str("too much memory or too many objects"),
        }
    }
}

impl std::error::Error for InstantiateError {}

#[derive(Debug)]
pub(crate) enum FuncKind {
    Wasm {
        instance: u32,
        module: Arc<Module>,
        /// Among the functions the module defines.
        index: u32,
    },
    Host(u32),
}

#[derive(Debug)]
pub(crate) struct Func {
    /// The function's type among those of the store, where equal types are one.
    pub ty: u32,
    pub kind: FuncKind,
}

#[derive(Debug)]
pub(crate) struct Table {
    pub element: ValType,
    pub elements: Vec<u64>,
    pub max: Option<u64>,
    pub wide: bool,
}

impl Table {
    /// Grows by `n` and gives the size before, or `None`.
    pub(crate) fn grow(&mut self, n: u64, value: u64) -> Option<u64> {
        let before = self.elements.len() as u64;
        let size = before.checked_add(n)?;
        if size > self.max.unwrap_or(MAX_TABLE).min(MAX_TABLE) {
            return None;
        }
        self.elements.try_reserve(n as usize).ok()?;
        self.elements.resize(size as usize, value);
        Some(before)
    }
}

#[derive(Debug)]
pub(crate) struct Memory {
    pub bytes: Vec<u8>,
    pub max: Option<u64>,
    pub wide: bool,
    /// It grew since [`Store::take_grown`] was asked.
    pub grown: bool,
}

/// A global's value and type.
#[derive(Clone, Copy, Debug)]
pub struct Global {
    pub value: u64,
    /// The high half of a `v128`.
    pub high: u64,
    pub ty: GlobalType,
}

#[derive(Debug)]
pub(crate) struct Instance {
    pub module: Arc<Module>,
    pub types: Box<[u32]>,
    pub funcs: Box<[u32]>,
    pub tables: Box<[u32]>,
    pub memories: Box<[u32]>,
    /// The first memory.
    pub memory: Option<u32>,
    pub globals: Box<[u32]>,
    pub elements: RefCell<Vec<Box<[u64]>>>,
    pub dropped_data: RefCell<Vec<bool>>,
}

/// Every function, table, memory and global of a number of instances that can use each other's.
#[derive(Debug)]
pub struct Store {
    type_ids: HashMap<FuncType, u32>,
    types: Vec<FuncType>,
    pub(crate) funcs: Vec<Func>,
    pub(crate) tables: Vec<Table>,
    pub(crate) memories: Vec<Memory>,
    pub(crate) globals: Vec<Global>,
    pub(crate) instances: Vec<Instance>,
    /// Bytes all memories together may still grow by.
    pub(crate) room: usize,
    pub(crate) stack: Vec<u64>,
    /// The first register free for a call from the host, and the calls in progress.
    pub(crate) top: usize,
    pub(crate) depth: usize,
    /// The work left before the host is asked whether to go on.
    pub(crate) turn: u32,
}

impl Store {
    /// A store whose memories hold at most `memory` bytes together.
    pub fn new(memory: usize) -> Self {
        Self {
            type_ids: HashMap::new(),
            types: Vec::new(),
            funcs: Vec::new(),
            tables: Vec::new(),
            memories: Vec::new(),
            globals: Vec::new(),
            instances: Vec::new(),
            room: memory,
            stack: Vec::new(),
            top: 0,
            depth: 0,
            turn: crate::run::TURN,
        }
    }

    fn type_id(&mut self, ty: &FuncType) -> u32 {
        if let Some(&id) = self.type_ids.get(ty) {
            return id;
        }
        let id = self.types.len() as u32;
        self.types.push(ty.clone());
        self.type_ids.insert(ty.clone(), id);
        id
    }

    /// A function of the host, which [`Host::call`] gets as `id`.
    pub fn host_func(&mut self, ty: &FuncType, id: u32) -> u32 {
        let ty = self.type_id(ty);
        self.funcs.push(Func {
            ty,
            kind: FuncKind::Host(id),
        });
        self.funcs.len() as u32 - 1
    }

    pub fn func_type(&self, func: u32) -> &FuncType {
        &self.types[self.funcs[func as usize].ty as usize]
    }

    /// What the host knows its own function as; `None` for one of a module.
    pub fn host_id(&self, func: u32) -> Option<u32> {
        match self.funcs[func as usize].kind {
            FuncKind::Host(id) => Some(id),
            FuncKind::Wasm { .. } => None,
        }
    }

    /// The function's index in its module (a host function has none), which is its name.
    pub fn index_in_module(&self, func: u32) -> Option<u32> {
        match &self.funcs[func as usize].kind {
            FuncKind::Host(_) => None,
            FuncKind::Wasm { module, index, .. } => Some(module.imported_funcs as u32 + index),
        }
    }

    pub fn new_memory(&mut self, limits: Limits) -> Option<u32> {
        let size = usize::try_from(limits.min).ok()?.checked_mul(PAGE)?;
        if size > self.room || self.memories.len() >= MAX_ENTITIES {
            return None;
        }
        self.memories.push(Memory {
            bytes: zeros(size)?,
            max: limits.max,
            wide: limits.wide,
            grown: false,
        });
        self.room -= size;
        Some(self.memories.len() as u32 - 1)
    }

    /// The bytes of a memory. The embedder may keep them elsewhere while no function runs, and
    /// must put as many back.
    pub fn memory(&mut self, memory: u32) -> &mut Vec<u8> {
        &mut self.memories[memory as usize].bytes
    }

    pub fn memory_max(&self, memory: u32) -> Option<u64> {
        self.memories[memory as usize].max
    }

    /// Whether the memory's addresses are `i64`s.
    pub fn is_wide(&self, memory: u32) -> bool {
        self.memories[memory as usize].wide
    }

    /// Grows a memory by `pages` and gives the pages it had, or `None` if it cannot.
    pub fn grow_memory(&mut self, memory: u32, pages: u64) -> Option<u64> {
        let memory = &mut self.memories[memory as usize];
        let before = grow(&mut memory.bytes, memory.max, &mut self.room, pages)?;
        memory.grown = true;
        Some(before)
    }

    /// Whether the memory grew, by any number of pages, since this was last asked.
    pub fn take_grown(&mut self, memory: u32) -> bool {
        std::mem::take(&mut self.memories[memory as usize].grown)
    }

    pub fn new_table(&mut self, ty: TableType, value: u64) -> Option<u32> {
        if self.tables.len() >= MAX_ENTITIES {
            return None;
        }
        let mut table = Table {
            element: ty.element,
            elements: Vec::new(),
            max: None,
            wide: ty.limits.wide,
        };
        table.grow(ty.limits.min, value)?;
        table.max = ty.limits.max;
        self.tables.push(table);
        Some(self.tables.len() as u32 - 1)
    }

    pub fn table_type(&self, table: u32) -> TableType {
        let table = &self.tables[table as usize];
        TableType {
            element: table.element,
            limits: Limits {
                min: table.elements.len() as u64,
                max: table.max,
                wide: table.wide,
            },
        }
    }

    pub fn table(&mut self, table: u32) -> &mut [u64] {
        &mut self.tables[table as usize].elements
    }

    pub fn grow_table(&mut self, table: u32, n: u64, value: u64) -> Option<u64> {
        self.tables[table as usize].grow(n, value)
    }

    /// The low half of `value` is all there is of one that is no `v128`.
    pub fn new_global(&mut self, ty: GlobalType, value: u128) -> u32 {
        let (value, high) = (value as u64, (value >> 64) as u64);
        self.globals.push(Global { value, high, ty });
        self.globals.len() as u32 - 1
    }

    pub fn global(&mut self, global: u32) -> &mut Global {
        &mut self.globals[global as usize]
    }

    /// Every `externref` in a table, a global or an element segment. The segments' `funcref`s are
    /// among them, so some may be for a number that is no `externref` anywhere.
    pub fn extern_refs(&self) -> impl Iterator<Item = u64> + '_ {
        let segments = self.instances.iter().flat_map(|instance| {
            let elements = instance.elements.borrow();
            let values: Vec<u64> = elements.iter().flatten().copied().collect();
            values
        });
        let tables = self
            .tables
            .iter()
            .filter(|t| t.element == ValType::ExternRef)
            .flat_map(|t| t.elements.iter().copied());
        let globals = self
            .globals
            .iter()
            .filter(|g| g.ty.value == ValType::ExternRef)
            .map(|g| g.value);
        tables.chain(globals).chain(segments)
    }

    /// Checks one import against what a module asks for.
    fn fits(&self, module: &Module, wanted: &ExternType, given: Extern) -> bool {
        match (wanted, given) {
            (ExternType::Func(ty), Extern::Func(f)) => {
                module.types[*ty as usize] == *self.func_type(f)
            }
            (ExternType::Table(ty), Extern::Table(t)) => {
                let has = self.table_type(t);
                has.element == ty.element && within(has.limits, ty.limits)
            }
            (ExternType::Memory(limits), Extern::Memory(m)) => {
                let memory = &self.memories[m as usize];
                let has = Limits {
                    min: (memory.bytes.len() / PAGE) as u64,
                    max: memory.max,
                    wide: memory.wide,
                };
                within(has, *limits)
            }
            (ExternType::Global(ty), Extern::Global(g)) => self.globals[g as usize].ty == *ty,
            _ => false,
        }
    }

    /// Makes an instance of `module` with one of `imports` for each of the module's. The caller
    /// runs the start function, if [`Store::start`] gives one.
    pub fn instantiate(
        &mut self,
        module: &Arc<Module>,
        imports: &[Extern],
    ) -> Result<u32, InstantiateError> {
        let missing = |import: &crate::Import, why: &str| {
            InstantiateError::Link(format!(
                "Import \"{}\" \"{}\": {why}",
                import.module, import.name
            ))
        };
        let (mut funcs, mut tables, mut memories, mut globals) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for (i, import) in module.imports.iter().enumerate() {
            let given = *imports
                .get(i)
                .ok_or_else(|| missing(import, "unknown import"))?;
            if !self.fits(module, &import.ty, given) {
                return Err(missing(import, "incompatible import type"));
            }
            match given {
                Extern::Func(x) => funcs.push(x),
                Extern::Table(x) => tables.push(x),
                Extern::Memory(x) => memories.push(x),
                Extern::Global(x) => globals.push(x),
            }
        }
        if self.funcs.len() + module.bodies.len() > MAX_ENTITIES
            || self.instances.len() >= MAX_ENTITIES
            || self.globals.len() + module.globals.len() > MAX_ENTITIES
        {
            return Err(InstantiateError::Limit);
        }
        let types: Box<[u32]> = module.types.iter().map(|ty| self.type_id(ty)).collect();
        let id = self.instances.len() as u32;
        for (index, ty) in module.funcs[module.imported_funcs..].iter().enumerate() {
            funcs.push(self.funcs.len() as u32);
            self.funcs.push(Func {
                ty: types[*ty as usize],
                kind: FuncKind::Wasm {
                    instance: id,
                    module: module.clone(),
                    index: index as u32,
                },
            });
        }
        for (ty, init) in &module.globals[globals.len()..] {
            let value = self.evaluate(init, &funcs, &globals);
            globals.push(self.new_global(*ty, value));
        }
        for (ty, init) in &module.tables[tables.len()..] {
            let value = init
                .as_ref()
                .map_or(0, |init| self.evaluate(init, &funcs, &globals) as u64);
            tables.push(self.new_table(*ty, value).ok_or(InstantiateError::Limit)?);
        }
        for limits in &module.memories[memories.len()..] {
            memories.push(self.new_memory(*limits).ok_or(InstantiateError::Limit)?);
        }
        let elements = module
            .elements
            .iter()
            .map(|segment| {
                let items = segment.items.iter();
                items
                    .map(|item| self.evaluate(item, &funcs, &globals) as u64)
                    .collect()
            })
            .collect();
        self.instances.push(Instance {
            module: module.clone(),
            types,
            funcs: funcs.into(),
            tables: tables.into(),
            memory: memories.first().copied(),
            memories: memories.into(),
            globals: globals.into(),
            elements: RefCell::new(elements),
            dropped_data: RefCell::new(vec![false; module.data.len()]),
        });
        self.fill(id).map_err(InstantiateError::Trap)?;
        Ok(id)
    }

    /// Writes the active segments.
    fn fill(&mut self, id: u32) -> Result<(), Trap> {
        let instance = &self.instances[id as usize];
        let module = instance.module.clone();
        for (i, segment) in module.elements.iter().enumerate() {
            if let Target::Active(table, offset) = &segment.target {
                let to = self.evaluate(offset, &instance.funcs, &instance.globals) as u64;
                let elements = instance.elements.borrow();
                let n = elements[i].len() as u64;
                let table = instance.tables[*table as usize] as usize;
                copy_in(&mut self.tables[table].elements, &elements[i], to, 0, n)
                    .ok_or(Trap::TableOutOfBounds)?;
            }
            if !matches!(segment.target, Target::Passive) {
                instance.elements.borrow_mut()[i] = Box::default();
            }
        }
        for (i, segment) in module.data.iter().enumerate() {
            if let Target::Active(memory, offset) = &segment.target {
                let to = self.evaluate(offset, &instance.funcs, &instance.globals) as u64;
                let from = &module.bytes[segment.bytes.clone()];
                let memory = instance.memories[*memory as usize] as usize;
                let memory = &mut self.memories[memory].bytes;
                copy_in(memory, from, to, 0, from.len() as u64).ok_or(Trap::MemoryOutOfBounds)?;
                instance.dropped_data.borrow_mut()[i] = true;
            }
        }
        Ok(())
    }

    fn evaluate(&self, expr: &[Const], funcs: &[u32], globals: &[u32]) -> u128 {
        let mut stack = Vec::new();
        for op in expr {
            let value = match *op {
                Const::Value(v) => u128::from(v),
                Const::Vector(v) => v,
                Const::Global(g) => {
                    let global = &self.globals[globals[g as usize] as usize];
                    u128::from(global.value) | u128::from(global.high) << 64
                }
                Const::Func(f) => u128::from(funcs[f as usize]) + 1,
                _ => {
                    let b = stack.pop().unwrap_or(0) as u64;
                    let a = stack.pop().unwrap_or(0) as u64;
                    u128::from(match op {
                        Const::Add32 => u64::from((a as u32).wrapping_add(b as u32)),
                        Const::Sub32 => u64::from((a as u32).wrapping_sub(b as u32)),
                        Const::Mul32 => u64::from((a as u32).wrapping_mul(b as u32)),
                        Const::Add64 => a.wrapping_add(b),
                        Const::Sub64 => a.wrapping_sub(b),
                        _ => a.wrapping_mul(b),
                    })
                }
            };
            stack.push(value);
        }
        stack.pop().unwrap_or(0)
    }

    /// The function to call once when the instance is made.
    pub fn start(&self, instance: u32) -> Option<u32> {
        let instance = &self.instances[instance as usize];
        instance.module.start.map(|f| instance.funcs[f as usize])
    }

    /// The export at `index` of the instance's module.
    pub fn export(&self, instance: u32, index: usize) -> Extern {
        let instance = &self.instances[instance as usize];
        let export = &instance.module.exports[index];
        let at = export.index as usize;
        match export.ty {
            ExternType::Func(_) => Extern::Func(instance.funcs[at]),
            ExternType::Table(_) => Extern::Table(instance.tables[at]),
            ExternType::Memory(_) => Extern::Memory(instance.memories[at]),
            ExternType::Global(_) => Extern::Global(instance.globals[at]),
        }
    }
}

/// Whether something of size `has` can be imported as `wanted`.
fn within(has: Limits, wanted: Limits) -> bool {
    has.wide == wanted.wide
        && has.min >= wanted.min
        && wanted
            .max
            .is_none_or(|max| has.max.is_some_and(|m| m <= max))
}

fn zeros(size: usize) -> Option<Vec<u8>> {
    // Asked for first, because `vec!` aborts when there is no memory; `vec!` then gets pages the
    // system has cleared, which cost nothing until they are used.
    drop(reserved(size)?);
    Some(vec![0; size])
}

fn reserved(size: usize) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(size).ok()?;
    Some(bytes)
}

/// Grows a memory's bytes by `pages` and gives the pages it had.
pub(crate) fn grow(
    bytes: &mut Vec<u8>,
    max: Option<u64>,
    room: &mut usize,
    pages: u64,
) -> Option<u64> {
    let before = (bytes.len() / PAGE) as u64;
    let size = before.checked_add(pages)?;
    let more = usize::try_from(pages).ok()?.checked_mul(PAGE)?;
    if size > max.unwrap_or(1 << 16).min(1 << 16) || more > *room {
        return None;
    }
    bytes.try_reserve(more).ok()?;
    bytes.resize(size as usize * PAGE, 0);
    *room -= more;
    Some(before)
}

fn at(address: u64) -> Option<usize> {
    usize::try_from(address).ok()
}

/// `memory.init` and `table.init`: copies `n` from `from` on in `source`, or nothing if either
/// range does not exist.
pub(crate) fn copy_in<T: Copy>(
    target: &mut [T],
    source: &[T],
    to: u64,
    from: u64,
    n: u64,
) -> Option<()> {
    let (to, from, n) = (at(to)?, at(from)?, at(n)?);
    let source = source.get(from..from.checked_add(n)?)?;
    target
        .get_mut(to..to.checked_add(n)?)?
        .copy_from_slice(source);
    Some(())
}

/// `memory.copy` and `table.copy` within one.
pub(crate) fn copy_within<T: Copy>(all: &mut [T], to: u64, from: u64, n: u64) -> Option<()> {
    let (to, from, n) = (at(to)?, at(from)?, at(n)?);
    if from.checked_add(n)? > all.len() || to.checked_add(n)? > all.len() {
        return None;
    }
    all.copy_within(from..from + n, to);
    Some(())
}

/// `memory.fill` and `table.fill`.
pub(crate) fn fill<T: Copy>(all: &mut [T], to: u64, value: T, n: u64) -> Option<()> {
    let to = at(to)?;
    all.get_mut(to..to.checked_add(at(n)?)?)?.fill(value);
    Some(())
}
