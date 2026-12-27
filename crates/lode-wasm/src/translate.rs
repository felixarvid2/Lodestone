//! From WebAssembly's stack code to register code ([`Op`]).
//!
//! The function is valid: `Module::new` ran the validator over it. The translator keeps a picture
//! of the stack at each point. What `local.get` and constants push stays a note in the picture
//! until an operation reads it, so most need no instruction; before control flow meets, every
//! value is put in the register that belongs to its place on the stack.
use wasmparser::{BlockType, FunctionBody, Operator};

use crate::{
    code::{Catch, Code, Far, Handler, Op, Reg, operations},
    heap::HeapOp,
    module::{Error, Module, heap_op, heap_store},
    simd::{Bin, Lane, Load, Part, Ter, Un, vectors},
    types::{FuncType, HeapType, RefType, ValType, slots},
};

/// Where a value on the stack is.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    /// In the register of its place.
    Own,
    Local(Reg),
    Const(u64),
    /// The high half of the vector whose low half is below this; it goes where that goes.
    High,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Block,
    Loop,
    If,
    Else,
    /// `try_table`, or the body of `try`.
    Try,
    /// What follows a `catch`: the exception is in the register at the block's height.
    Catch,
}

struct Frame<'a> {
    kind: Kind,
    /// The stack under the block's parameters.
    height: usize,
    params: &'a [ValType],
    results: &'a [ValType],
    /// A loop's first operation.
    start: u32,
    /// The branches to the end of the block.
    exits: Vec<u32>,
    /// The branch an `if` takes to its `else`.
    other: Option<u32>,
    /// The clauses of a `try_table`.
    clauses: Vec<wasmparser::Catch>,
    /// The place of the handler of a `try` whose body has ended.
    handler: Option<usize>,
}

impl Frame<'_> {
    /// The registers of the values a branch takes along.
    fn arity(&self) -> usize {
        slots(if self.kind == Kind::Loop {
            self.params
        } else {
            self.results
        })
    }
}

/// More notes than this on the stack are not worth the searches.
const MAX_NOTES: usize = 64;

struct Translator<'a> {
    module: &'a Module,
    ops: Vec<Op>,
    wide: Vec<u64>,
    far: Vec<Far>,
    casts: Vec<RefType>,
    heap: Vec<HeapOp>,
    handlers: Vec<Handler>,
    stack: Vec<Place>,
    /// Below this the stack holds `Own` places only.
    settled: usize,
    frames: Vec<Frame<'a>>,
    /// The register of each local and whether it is a vector, if any is one. Otherwise a local's
    /// register is its number.
    map: Option<Vec<(Reg, bool)>>,
    /// The registers of all locals.
    locals: usize,
    highest: usize,
    /// The last operation calculated the value on top of the stack, and nothing jumps to after it.
    fresh: bool,
    /// Blocks opened in code that cannot be reached, and whether we are in such code.
    skipping: Option<usize>,
}

pub(crate) fn function<'a>(
    module: &'a Module,
    ty: &'a FuncType,
    body: &FunctionBody<'_>,
) -> Result<Code, Error> {
    let params = slots(&ty.params);
    let mut locals = params;
    let mut vectors = params > ty.params.len();
    for group in body.get_locals_reader()? {
        let (n, ty) = group?;
        let vector = ty == wasmparser::ValType::V128;
        vectors |= vector && n > 0;
        locals += n as usize * if vector { 2 } else { 1 };
    }
    if locals > usize::from(Reg::MAX) {
        return Err(Error::unsupported("function: too many locals"));
    }
    let map = if vectors {
        Some(map_locals(ty, body, locals)?)
    } else {
        None
    };
    let mut t = Translator {
        module,
        ops: Vec::new(),
        wide: Vec::new(),
        far: Vec::new(),
        casts: Vec::new(),
        heap: Vec::new(),
        handlers: Vec::new(),
        stack: Vec::new(),
        settled: 0,
        frames: vec![Frame {
            kind: Kind::Block,
            height: 0,
            params: &[],
            results: &ty.results,
            start: 0,
            exits: Vec::new(),
            other: None,
            clauses: Vec::new(),
            handler: None,
        }],
        map,
        locals,
        highest: 0,
        fresh: false,
        skipping: None,
    };
    for op in body.get_operators_reader()? {
        t.operator(op?)?;
    }
    // A call puts results where its arguments were, which may be more registers.
    let registers = (t.locals + t.highest).max(slots(&ty.results));
    if registers > usize::from(Reg::MAX) {
        return Err(Error::unsupported("function: too many registers"));
    }
    Ok(Code {
        ops: t.ops.into(),
        wide: t.wide.into(),
        far: t.far.into(),
        casts: t.casts.into(),
        heap: t.heap.into(),
        handlers: t.handlers.into(),
        params: params as u32,
        locals: t.locals as u32,
        registers: registers as u32,
    })
}

/// The registers of the parameters and locals of a function that has vectors among them.
#[cold]
fn map_locals(
    ty: &FuncType,
    body: &FunctionBody<'_>,
    registers: usize,
) -> Result<Vec<(Reg, bool)>, Error> {
    let mut map = Vec::with_capacity(registers);
    let mut next: Reg = 0;
    let mut add = |vector: bool| {
        map.push((next, vector));
        next += if vector { 2 } else { 1 };
    };
    for param in &ty.params {
        add(*param == ValType::V128);
    }
    for group in body.get_locals_reader()? {
        let (n, ty) = group?;
        for _ in 0..n {
            add(ty == wasmparser::ValType::V128);
        }
    }
    Ok(map)
}

macro_rules! numeric {
    (
        bin { $(($bin:ident, $bin_i:ident, $($_1:tt)*),)* }
        cmp { $(($cmp:ident, $cmp_i:ident, $($_2:tt)*),)* }
        fbin { $(($fbin:ident, $($_3:tt)*),)* }
        trybin { $(($tbin:ident, $($_4:tt)*),)* }
        un { $(($un:ident, $($_5:tt)*),)* }
        tryun { $(($tun:ident, $($_6:tt)*),)* }
        load { $(($load:ident, $($_7:tt)*),)* }
        store { $(($store:ident, $($_8:tt)*),)* }
    ) => {
        impl Translator<'_> {
            /// The operations of the table in `code.rs`. False if `op` is not one.
            fn numeric(&mut self, op: &Operator<'_>) -> bool {
                match op {
                    $(Operator::$bin => self.binary(
                        |d, a, b| Op::$bin { d, a, b },
                        |d, a, b| Op::$bin_i { d, a, b },
                    ),)*
                    $(Operator::$cmp => self.binary(
                        |d, a, b| Op::$cmp { d, a, b },
                        |d, a, b| Op::$cmp_i { d, a, b },
                    ),)*
                    $(Operator::$fbin => self.binary_plain(|d, a, b| Op::$fbin { d, a, b }),)*
                    $(Operator::$tbin => self.binary_plain(|d, a, b| Op::$tbin { d, a, b }),)*
                    $(Operator::$un => {
                        let a = self.pop();
                        self.push_op(|d| Op::$un { d, a });
                    })*
                    $(Operator::$tun => {
                        let a = self.pop();
                        self.push_op(|d| Op::$tun { d, a });
                    })*
                    $(Operator::$load { memarg } => {
                        let a = self.pop();
                        let off = self.offset(memarg);
                        self.push_op(|d| Op::$load { d, a, off });
                    })*
                    $(Operator::$store { memarg } => {
                        let v = self.pop();
                        let a = self.pop();
                        let off = self.offset(memarg);
                        self.emit(Op::$store { a, v, off });
                    })*
                    _ => return false,
                }
                true
            }
        }
    };
}
operations!(numeric);

macro_rules! vector {
    (
        un { $(($un:ident, $($_1:tt)*),)* }
        bin { $(($bin:ident, $($_2:tt)*),)* }
        ter { $(($ter:ident, $($_3:tt)*),)* }
        shift { $(($shift:ident, $($_4:tt)*),)* }
        test { $(($test:ident, $($_5:tt)*),)* }
        extract { $(($extract:ident, $($_6:tt)*),)* }
        replace { $(($replace:ident, $($_7:tt)*),)* }
        splat { $(($splat:ident, $($_8:tt)*),)* }
        load { $(($load:ident, $($_9:tt)*),)* }
    ) => {
        impl Translator<'_> {
            /// The operations of the table in `simd.rs`. False if `op` is not one.
            fn vector(&mut self, op: &Operator<'_>) -> bool {
                match *op {
                    $(Operator::$un => {
                        let a = self.pop_vector();
                        self.push_vector_op(|d| Op::Vector1 { d, a, op: Un::$un });
                    })*
                    $(Operator::$bin => {
                        let b = self.pop_vector();
                        let a = self.pop_vector();
                        self.push_vector_op(|d| Op::Vector2 { d, a, b, op: Bin::$bin });
                    })*
                    $(Operator::$ter => {
                        let c = self.pop_vector();
                        let b = self.pop_vector();
                        let a = self.pop_vector();
                        self.push_vector_op(|d| Op::Vector3 { d, a, b, c, op: Ter::$ter });
                    })*
                    $(Operator::$shift => {
                        let b = self.pop();
                        let a = self.pop_vector();
                        self.push_vector_op(|d| Op::Vector2 { d, a, b, op: Bin::$shift });
                    })*
                    $(Operator::$test => {
                        let a = self.pop_vector();
                        self.push_op(|d| Op::Test { d, a, op: Un::$test });
                    })*
                    $(Operator::$extract { lane } => {
                        let a = self.pop_vector();
                        self.push_op(|d| Op::Extract { d, a, lane, op: Lane::$extract });
                    })*
                    $(Operator::$replace { lane } => {
                        let v = self.pop();
                        let a = self.pop_vector();
                        self.push_vector_op(|d| Op::Replace {
                            d, a, v, lane, op: Lane::$replace,
                        });
                    })*
                    $(Operator::$splat => {
                        let a = self.pop();
                        self.push_vector_op(|d| Op::Vector1 { d, a, op: Un::$splat });
                    })*
                    $(Operator::$load { memarg } => {
                        let a = self.pop();
                        let off = self.offset(&memarg);
                        self.push_vector_op(|d| Op::LoadLanes { d, a, off, op: Load::$load });
                    })*
                    _ => return self.vector_memory(op),
                }
                true
            }
        }
    };
}
vectors!(vector);

/// A constant operand as an immediate, if it is one: the low 32 bits of a 32-bit value, or a
/// 64-bit value that is a sign-extended 32-bit one. `wide` says which kind the operation takes.
fn immediate(value: u64, wide: bool) -> Option<i32> {
    if wide {
        i32::try_from(value.cast_signed()).ok()
    } else {
        Some(value as i32)
    }
}

impl<'a> Translator<'a> {
    fn emit(&mut self, op: Op) {
        self.fresh = false;
        self.ops.push(op);
    }

    /// The register of place `index` on the stack. One past the last the translator allows is
    /// caught at the end of the function, before the code can run.
    fn register(&self, index: usize) -> Reg {
        (self.locals + index).min(usize::from(Reg::MAX)) as Reg
    }

    fn push(&mut self, place: Place) {
        self.stack.push(place);
        self.highest = self.highest.max(self.stack.len());
        self.fresh = false;
    }

    fn push_vector(&mut self, place: Place) {
        self.push(place);
        self.push(Place::High);
    }

    /// Emits the operation that calculates a vector and pushes it.
    fn push_vector_op(&mut self, op: impl FnOnce(Reg) -> Op) {
        let d = self.register(self.stack.len());
        self.emit(op(d));
        self.push_vector(Place::Own);
        self.fresh = true;
    }

    /// Pops a vector into some registers, and gives the first.
    fn pop_vector(&mut self) -> Reg {
        self.pop_place();
        self.pop()
    }

    fn is_vector(&self) -> bool {
        self.stack.last() == Some(&Place::High)
    }

    /// Whether the value at `index` is a vector.
    fn is_vector_at(&self, index: usize) -> bool {
        self.stack.get(index + 1) == Some(&Place::High)
    }

    /// The offset of an access for its operation. One that is not to a first memory of 32-bit
    /// addresses has an [`Op::Far`] before it.
    fn offset(&mut self, memarg: &wasmparser::MemArg) -> u32 {
        let memory = match memarg.target {
            wasmparser::MemArgTarget::Memory(memory) => memory,
            // Not without the proposal, which is off.
            wasmparser::MemArgTarget::Array(_) => 0,
        };
        let wide = self.module.memories[memory as usize].wide;
        if wide || memory != 0 {
            self.far.push(Far {
                memory,
                offset: memarg.offset,
                wide,
            });
            let i = self.far.len() as u32 - 1;
            self.emit(Op::Far { i });
        }
        memarg.offset as u32
    }

    /// The vector operations with an operand of their own kind.
    fn vector_memory(&mut self, op: &Operator<'_>) -> bool {
        use Operator as O;
        match *op {
            O::V128Load { memarg } => {
                let a = self.pop();
                let off = self.offset(&memarg);
                self.push_vector_op(|d| Op::LoadVector { d, a, off });
            }
            O::V128Store { memarg } => {
                let v = self.pop_vector();
                let a = self.pop();
                let off = self.offset(&memarg);
                self.emit(Op::StoreVector { a, v, off });
            }
            O::V128Load8Lane { memarg, lane } => self.load_lane(&memarg, Part::new(0, lane)),
            O::V128Load16Lane { memarg, lane } => self.load_lane(&memarg, Part::new(1, lane)),
            O::V128Load32Lane { memarg, lane } => self.load_lane(&memarg, Part::new(2, lane)),
            O::V128Load64Lane { memarg, lane } => self.load_lane(&memarg, Part::new(3, lane)),
            O::V128Store8Lane { memarg, lane } => self.store_lane(&memarg, Part::new(0, lane)),
            O::V128Store16Lane { memarg, lane } => self.store_lane(&memarg, Part::new(1, lane)),
            O::V128Store32Lane { memarg, lane } => self.store_lane(&memarg, Part::new(2, lane)),
            O::V128Store64Lane { memarg, lane } => self.store_lane(&memarg, Part::new(3, lane)),
            O::V128Const { value } => {
                let value = value.i128().cast_unsigned();
                let d = self.register(self.stack.len());
                let high = self.register(self.stack.len() + 1);
                self.constant(d, value as u64);
                self.constant(high, (value >> 64) as u64);
                self.push_vector(Place::Own);
            }
            O::I8x16Shuffle { lanes } => {
                let b = self.pop_vector();
                let a = self.pop_vector();
                let lanes = u128::from_le_bytes(lanes);
                let i = self.wide.len() as u32;
                self.wide.extend([lanes as u64, (lanes >> 64) as u64]);
                self.push_vector_op(|d| Op::Shuffle { d, a, b, i });
            }
            _ => return false,
        }
        true
    }

    /// The address and the vector are in registers side by side.
    fn load_lane(&mut self, memarg: &wasmparser::MemArg, part: Part) {
        let at = self.pop_run(3);
        let off = self.offset(memarg);
        self.push_vector_op(|d| Op::LoadLane { d, at, off, part });
    }

    fn store_lane(&mut self, memarg: &wasmparser::MemArg, part: Part) {
        let v = self.pop_vector();
        let a = self.pop();
        let off = self.offset(memarg);
        self.emit(Op::StoreLane { a, v, off, part });
    }

    /// Emits the operation that calculates a value and pushes it.
    fn push_op(&mut self, op: impl FnOnce(Reg) -> Op) {
        let d = self.register(self.stack.len());
        self.emit(op(d));
        self.push(Place::Own);
        self.fresh = true;
    }

    fn constant(&mut self, d: Reg, value: u64) {
        let op = match i32::try_from(value.cast_signed()) {
            Ok(v) => Op::Const { d, v },
            Err(_) => {
                self.wide.push(value);
                Op::ConstWide {
                    d,
                    i: self.wide.len() as u32 - 1,
                }
            }
        };
        self.emit(op);
    }

    fn pop_place(&mut self) -> Place {
        let place = self.stack.pop().unwrap_or(Place::Own);
        self.settled = self.settled.min(self.stack.len());
        place
    }

    /// Pops a value into some register: the one it is in, or that of its place.
    fn pop(&mut self) -> Reg {
        let place = self.pop_place();
        let own = self.register(self.stack.len());
        match place {
            Place::Own | Place::High => own,
            Place::Local(r) => r,
            Place::Const(v) => {
                self.constant(own, v);
                own
            }
        }
    }

    fn settle_one(&mut self, index: usize) {
        let d = self.register(index);
        let place = self.stack[index];
        if matches!(place, Place::Own | Place::High) {
            return;
        }
        self.stack[index] = Place::Own;
        self.put(d, place, self.is_vector_at(index));
    }

    /// Emits what puts the value at a place in register `d`.
    fn put(&mut self, d: Reg, place: Place, vector: bool) {
        match place {
            Place::Own | Place::High => {}
            Place::Local(a) if vector => self.emit(Op::CopyVector { d, a }),
            Place::Local(a) => self.emit(Op::Copy { d, a }),
            Place::Const(v) => self.constant(d, v),
        }
    }

    /// Puts the values from place `from` in their registers.
    fn settle_from(&mut self, from: usize) {
        for index in from.max(self.settled)..self.stack.len() {
            self.settle_one(index);
        }
        if from <= self.settled {
            self.settled = self.stack.len();
        }
    }

    fn settle(&mut self) {
        self.settle_from(0);
    }

    fn binary(&mut self, op: fn(Reg, Reg, Reg) -> Op, with: fn(Reg, Reg, i32) -> Op) {
        if let Some(&Place::Const(value)) = self.stack.last() {
            let wide = is_wide(with(0, 0, 0));
            if let Some(b) = immediate(value, wide) {
                self.pop_place();
                let a = self.pop();
                return self.push_op(|d| with(d, a, b));
            }
        }
        self.binary_plain(op);
    }

    fn binary_plain(&mut self, op: impl FnOnce(Reg, Reg, Reg) -> Op) {
        let b = self.pop();
        let a = self.pop();
        self.push_op(|d| op(d, a, b));
    }

    /// Pops `n` values that must lie in their registers, in order, and gives the first register.
    fn pop_run(&mut self, n: usize) -> Reg {
        let from = self.stack.len() - n.min(self.stack.len());
        self.settle_from(from);
        self.stack.truncate(from);
        self.settled = self.settled.min(from);
        self.fresh = false;
        self.register(from)
    }

    /// Pushes values of these types that are in their registers.
    fn push_run(&mut self, types: &[ValType]) {
        for ty in types {
            self.push(Place::Own);
            if *ty == ValType::V128 {
                self.push(Place::High);
            }
        }
    }

    fn write_local(&mut self, local: Reg, vector: bool, keep: bool) {
        // Notes about the old value become copies of it.
        let end = self.stack.len() - if vector { 2 } else { 1 };
        if self.stack.len() - self.settled > MAX_NOTES {
            self.settle();
        }
        let mut saved = false;
        for index in self.settled..end {
            if self.stack[index] == Place::Local(local) {
                self.settle_one(index);
                saved = true;
            }
        }
        let fresh = self.fresh && !saved;
        if vector {
            self.pop_place();
        }
        let place = self.pop_place();
        match place {
            Place::Own | Place::High => {
                let a = self.register(self.stack.len());
                match self.ops.last_mut().filter(|_| fresh).and_then(Op::result) {
                    Some(d) => {
                        *d = local;
                        self.fresh = false;
                    }
                    None => self.put(local, Place::Local(a), vector),
                }
            }
            Place::Local(a) if a == local => {}
            place => self.put(local, place, vector),
        }
        if keep {
            self.push(Place::Local(local));
            if vector {
                self.push(Place::High);
            }
        }
    }

    // ---- control flow ----

    fn here(&self) -> u32 {
        self.ops.len() as u32
    }

    /// The types of a block's parameters and results.
    fn signature(&self, ty: BlockType) -> (&'a [ValType], &'a [ValType]) {
        match ty {
            BlockType::Empty => (&[], &[]),
            BlockType::Type(wasmparser::ValType::V128) => (&[], &[ValType::V128]),
            // Any other takes one register.
            BlockType::Type(_) => (&[], &[ValType::I64]),
            BlockType::FuncType(i) => {
                let ty = self.module.type_at(i);
                (&ty.params, &ty.results)
            }
        }
    }

    fn open(&mut self, kind: Kind, ty: BlockType, other: Option<u32>) {
        let (params, results) = self.signature(ty);
        self.frames.push(Frame {
            kind,
            height: self.stack.len() - slots(params),
            params,
            results,
            start: self.here(),
            exits: Vec::new(),
            other,
            clauses: Vec::new(),
            handler: None,
        });
        self.fresh = false;
    }

    /// Pops a condition and gives the branch that is taken when it holds (or does not), after
    /// settling the values below it. Its target is not set.
    fn condition(&mut self, holds: bool) -> Op {
        let compared = if self.fresh && self.stack.last() == Some(&Place::Own) {
            self.ops
                .last()
                .and_then(|op| if holds { Some(*op) } else { op.negated() })
                .and_then(Op::branch)
        } else {
            None
        };
        if let Some(branch) = compared {
            // What the comparison read is a local, or a register above those settled now.
            self.ops.pop();
            self.pop_place();
            self.fresh = false;
            self.settle();
            return branch;
        }
        let c = self.pop();
        self.settle();
        if holds {
            Op::BrIf { c, to: 0 }
        } else {
            Op::BrIfZero { c, to: 0 }
        }
    }

    /// Emits a branch out of (or to the start of) the `depth`th block around.
    fn branch(&mut self, mut op: Op, depth: u32) {
        let index = self.frames.len() - 1 - depth as usize;
        let at = self.here();
        let frame = &mut self.frames[index];
        if frame.kind == Kind::Loop {
            if let Some(to) = op.target() {
                *to = frame.start;
            }
        } else {
            frame.exits.push(at);
        }
        self.emit(op);
    }

    /// The copies that put the top values where the branch's target expects them. They lie at or
    /// above that, so copying upwards overwrites none that is still to be read.
    fn moves(&self, depth: u32) -> Option<(usize, usize, usize)> {
        let frame = &self.frames[self.frames.len() - 1 - depth as usize];
        let n = frame.arity();
        let from = self.stack.len() - n;
        (n > 0 && from != frame.height).then_some((frame.height, from, n))
    }

    fn move_values(&mut self, (to, from, n): (usize, usize, usize)) {
        for i in 0..n {
            let d = self.register(to + i);
            let place = match self.stack[from + i] {
                Place::Own => Place::Local(self.register(from + i)),
                place => place,
            };
            self.put(d, place, self.is_vector_at(from + i));
        }
    }

    /// `br`, and the end of `return`.
    fn jump(&mut self, depth: u32) {
        if depth as usize == self.frames.len() - 1 {
            return self.leave();
        }
        match self.moves(depth) {
            Some(moves) => self.move_values(moves),
            None => {
                let n = self.frames[self.frames.len() - 1 - depth as usize].arity();
                self.settle_from(self.stack.len() - n);
            }
        }
        self.branch(Op::Br { to: 0 }, depth);
    }

    /// Emits code that leaves, when all values are settled, and goes on with the same stack.
    fn aside(&mut self, code: impl FnOnce(&mut Self)) {
        let from = self.stack.len() - slots(self.frames[0].results).min(self.stack.len());
        let taken = self.stack[from..].to_vec();
        code(self);
        self.stack.truncate(from);
        self.stack.extend(taken);
        self.settled = self.stack.len();
        self.fresh = false;
    }

    /// Returns the values on top of the stack.
    fn leave(&mut self) {
        let n = slots(self.frames[0].results);
        match n {
            0 => self.emit(Op::Return),
            1 => {
                let a = self.pop();
                self.emit(Op::ReturnOne { a });
            }
            _ => {
                let from = self.pop_run(n);
                self.emit(Op::ReturnMany { from, n: n as Reg });
            }
        }
    }

    /// The code after this cannot be reached until the block ends.
    fn unreachable(&mut self) {
        self.skipping = Some(0);
        self.fresh = false;
    }

    /// The stack as it is when a block's branches and its last operation meet.
    fn meet(&mut self, height: usize, values: &[ValType]) {
        self.stack.truncate(height);
        self.settled = height;
        self.push_run(values);
        self.settled = self.stack.len();
        self.fresh = false;
    }

    fn patch(&mut self, at: u32) {
        let here = self.here();
        if let Some(to) = self.ops[at as usize].target() {
            *to = here;
        }
    }

    fn otherwise(&mut self, reachable: bool) {
        if reachable {
            self.settle();
            self.branch(Op::Br { to: 0 }, 0);
        }
        let Some(frame) = self.frames.last_mut() else {
            return;
        };
        frame.kind = Kind::Else;
        let (height, params, other) = (frame.height, frame.params, frame.other.take());
        if let Some(at) = other {
            self.patch(at);
        }
        self.meet(height, params);
    }

    fn end(&mut self, reachable: bool) {
        if self.frames.len() == 1 {
            if reachable {
                self.leave();
            }
            self.frames.pop();
            return;
        }
        if reachable && self.frames[self.frames.len() - 1].kind == Kind::Catch {
            // The results move down to where the exception is.
            self.jump(0);
        } else if reachable {
            self.settle();
        }
        let Some(mut frame) = self.frames.pop() else {
            return;
        };
        if !frame.clauses.is_empty() {
            self.clauses(&mut frame, reachable);
        }
        for at in frame.exits.into_iter().chain(frame.other) {
            self.patch(at);
        }
        self.meet(frame.height, frame.results);
    }

    fn operator(&mut self, op: Operator<'_>) -> Result<(), Error> {
        if let Some(depth) = self.skipping {
            match op {
                Operator::Block { .. }
                | Operator::Loop { .. }
                | Operator::If { .. }
                | Operator::Try { .. }
                | Operator::TryTable { .. } => self.skipping = Some(depth + 1),
                Operator::Catch { tag_index } if depth == 0 => {
                    self.skipping = None;
                    self.catch(Some(tag_index), false);
                }
                Operator::CatchAll if depth == 0 => {
                    self.skipping = None;
                    self.catch(None, false);
                }
                Operator::Delegate { relative_depth } if depth == 0 => {
                    self.skipping = None;
                    self.delegate(relative_depth, false);
                }
                Operator::Delegate { .. } => self.skipping = Some(depth - 1),
                Operator::Else if depth == 0 => {
                    self.skipping = None;
                    self.otherwise(false);
                }
                Operator::End if depth == 0 => {
                    self.skipping = None;
                    self.end(false);
                }
                Operator::End => self.skipping = Some(depth - 1),
                _ => {}
            }
            return Ok(());
        }
        // `x == 0` of a comparison is the opposite comparison.
        if matches!(op, Operator::I32Eqz | Operator::I64Eqz) {
            if self.fresh
                && let Some(last) = self.ops.last_mut()
                && let Some(opposite) = last.negated()
            {
                *last = opposite;
                return Ok(());
            }
            let a = self.pop();
            self.push_op(|d| match op {
                Operator::I32Eqz => Op::I32EqI { d, a, b: 0 },
                _ => Op::I64EqI { d, a, b: 0 },
            });
            return Ok(());
        }
        if self.numeric(&op) || self.vector(&op) || self.reference(&op)? {
            return Ok(());
        }
        match op {
            Operator::Nop => {}
            Operator::Unreachable => {
                self.emit(Op::Unreachable);
                self.unreachable();
            }
            Operator::Block { blockty } => {
                self.settle();
                self.open(Kind::Block, blockty, None);
            }
            Operator::Loop { blockty } => {
                self.settle();
                self.open(Kind::Loop, blockty, None);
            }
            Operator::If { blockty } => {
                let branch = self.condition(false);
                let at = self.here();
                self.emit(branch);
                self.open(Kind::If, blockty, Some(at));
            }
            Operator::Else => self.otherwise(true),
            Operator::End => self.end(true),
            Operator::Br { relative_depth } => {
                self.jump(relative_depth);
                self.unreachable();
            }
            Operator::BrIf { relative_depth } => {
                let outermost = relative_depth as usize == self.frames.len() - 1;
                // The condition is not one of the values that move.
                let condition = self.stack.pop();
                let moves = self.moves(relative_depth);
                self.stack.extend(condition);
                if outermost || moves.is_some() {
                    let branch = self.condition(false);
                    self.branch_around(branch, relative_depth);
                } else {
                    let branch = self.condition(true);
                    self.branch(branch, relative_depth);
                }
            }
            Operator::BrTable { targets } => self.table(&targets)?,
            Operator::Return => {
                self.leave();
                self.unreachable();
            }
            Operator::Call { function_index } => {
                let ty = self.module.func_type(function_index);
                let at = self.pop_run(slots(&ty.params));
                let f = function_index;
                self.emit(Op::Call { at, f });
                self.push_run(&ty.results);
            }
            Operator::ReturnCall { function_index } => {
                let ty = self.module.func_type(function_index);
                let at = self.pop_run(slots(&ty.params));
                let f = function_index;
                self.emit(Op::TailCall { at, f });
                self.after_tail_call(&ty.results);
            }
            Operator::ReturnCallIndirect {
                type_index,
                table_index,
            } => {
                let i = self.pop();
                let ty = self.module.type_at(type_index);
                let at = self.pop_run(slots(&ty.params));
                let table = narrow(table_index)?;
                self.emit(Op::TailCallIndirect {
                    i,
                    at,
                    table,
                    ty: type_index,
                });
                self.after_tail_call(&ty.results);
            }
            Operator::CallIndirect {
                type_index,
                table_index,
            } => {
                let i = self.pop();
                let ty = self.module.type_at(type_index);
                // `i` may be in the register right after the arguments; none is written over it.
                let at = self.pop_run(slots(&ty.params));
                let table = narrow(table_index)?;
                self.emit(Op::CallIndirect {
                    i,
                    at,
                    table,
                    ty: type_index,
                });
                self.push_run(&ty.results);
            }
            Operator::Drop => {
                if self.is_vector() {
                    self.pop_place();
                }
                self.pop_place();
                self.fresh = false;
            }
            Operator::Select | Operator::TypedSelect { .. } => {
                let c = self.pop();
                if self.is_vector() {
                    let b = self.pop_vector();
                    let a = self.pop_vector();
                    self.push_vector_op(|d| Op::SelectVector { d, a, b, c });
                } else {
                    let b = self.pop();
                    let a = self.pop();
                    self.push_op(|d| Op::Select { d, a, b, c });
                }
            }
            Operator::LocalGet { local_index } => {
                let (local, vector) = self.local(local_index)?;
                self.push(Place::Local(local));
                if vector {
                    self.push(Place::High);
                }
            }
            Operator::LocalSet { local_index } => {
                let (local, vector) = self.local(local_index)?;
                self.write_local(local, vector, false);
            }
            Operator::LocalTee { local_index } => {
                let (local, vector) = self.local(local_index)?;
                self.write_local(local, vector, true);
            }
            Operator::GlobalGet { global_index } => {
                let g = global_index;
                if self.module.globals[g as usize].0.value == ValType::V128 {
                    self.push_vector_op(|d| Op::GetVector { d, g });
                } else {
                    self.push_op(|d| Op::GlobalGet { d, g });
                }
            }
            Operator::GlobalSet { global_index } => {
                let g = global_index;
                if self.is_vector() {
                    let a = self.pop_vector();
                    self.emit(Op::SetVector { a, g });
                } else {
                    let a = self.pop();
                    self.emit(Op::GlobalSet { a, g });
                }
            }
            Operator::I32Const { value } => {
                self.push(Place::Const(u64::from(value.cast_unsigned())));
            }
            Operator::I64Const { value } => self.push(Place::Const(value.cast_unsigned())),
            Operator::F32Const { value } => self.push(Place::Const(u64::from(value.bits()))),
            Operator::F64Const { value } => self.push(Place::Const(value.bits())),
            // A register holds the bits of a value of either type.
            Operator::I32ReinterpretF32
            | Operator::I64ReinterpretF64
            | Operator::F32ReinterpretI32
            | Operator::F64ReinterpretI64 => {}
            Operator::RefNull { .. } => self.push(Place::Const(0)),
            Operator::RefIsNull => {
                let a = self.pop();
                self.push_op(|d| Op::I64EqI { d, a, b: 0 });
            }
            Operator::RefFunc { function_index } => {
                self.push_op(|d| Op::RefFunc {
                    d,
                    f: function_index,
                });
            }
            Operator::MemorySize { mem } => {
                let m = narrow(mem)?;
                self.push_op(|d| Op::MemorySize { d, m });
            }
            Operator::MemoryGrow { mem } => {
                let m = narrow(mem)?;
                let a = self.pop();
                self.push_op(|d| Op::MemoryGrow { d, a, m });
            }
            Operator::MemoryFill { mem } => {
                let m = narrow(mem)?;
                let [d, v, n] = self.three();
                self.emit(Op::MemoryFill { d, v, n, m });
            }
            Operator::MemoryCopy { dst_mem, src_mem } => {
                let (to, from) = (narrow(dst_mem)?, narrow(src_mem)?);
                let [d, s, n] = self.three();
                self.emit(Op::MemoryCopy { d, s, n, to, from });
            }
            Operator::MemoryInit { data_index, mem } => {
                let m = narrow(mem)?;
                let at = self.pop_run(3);
                self.emit(Op::MemoryInit {
                    at,
                    m,
                    data: data_index,
                });
            }
            Operator::DataDrop { data_index } => self.emit(Op::DataDrop { data: data_index }),
            Operator::TableGet { table } => {
                let i = self.pop();
                self.push_op(|d| Op::TableGet { d, i, table });
            }
            Operator::TableSet { table } => {
                let v = self.pop();
                let i = self.pop();
                self.emit(Op::TableSet { i, v, table });
            }
            Operator::TableSize { table } => self.push_op(|d| Op::TableSize { d, table }),
            Operator::TableGrow { table } => {
                let n = self.pop();
                let v = self.pop();
                self.push_op(|d| Op::TableGrow { d, v, n, table });
            }
            Operator::TableFill { table } => {
                let [i, v, n] = self.three();
                self.emit(Op::TableFill { i, v, n, table });
            }
            Operator::TableCopy {
                dst_table,
                src_table,
            } => {
                let at = self.pop_run(3);
                let (dst, src) = (narrow(dst_table)?, narrow(src_table)?);
                self.emit(Op::TableCopy { at, dst, src });
            }
            Operator::TableInit { elem_index, table } => {
                let at = self.pop_run(3);
                let table = narrow(table)?;
                self.emit(Op::TableInit {
                    at,
                    table,
                    elem: elem_index,
                });
            }
            Operator::ElemDrop { elem_index } => self.emit(Op::ElemDrop { elem: elem_index }),
            _ => return Err(Error::unsupported("instruction")),
        }
        Ok(())
    }

    /// Emits a branch by way of code of its own, which `not` jumps over. All values are settled.
    fn branch_around(&mut self, not: Op, depth: u32) {
        let at = self.here();
        self.emit(not);
        if depth as usize == self.frames.len() - 1 {
            self.aside(Self::leave);
        } else {
            if let Some(moves) = self.moves(depth) {
                self.move_values(moves);
            }
            self.branch(Op::Br { to: 0 }, depth);
        }
        self.patch(at);
        self.settled = self.stack.len();
        self.fresh = false;
    }

    /// A branch taken when `taken` goes, and not when `not` does. All values are settled.
    fn branch_if(&mut self, taken: Op, not: Op, depth: u32) {
        if depth as usize == self.frames.len() - 1 || self.moves(depth).is_some() {
            self.branch_around(not, depth);
        } else {
            self.branch(taken, depth);
        }
    }

    /// The operations on references, but for those that numbers have too. False if `op` is not
    /// one.
    fn reference(&mut self, op: &Operator<'_>) -> Result<bool, Error> {
        if let Some((op, n, ty)) = heap_op(&self.module.types, op)? {
            let at = self.pop_run(n);
            self.heap_op(op, at);
            self.push_run(&[ty]);
            return Ok(true);
        }
        if let Some((op, n)) = heap_store(&self.module.types, op) {
            let at = self.pop_run(n);
            self.heap_op(op, at);
            return Ok(true);
        }
        match *op {
            // These are the same number.
            Operator::AnyConvertExtern | Operator::ExternConvertAny => {}
            Operator::RefEq => self.binary_plain(|d, a, b| Op::I64Eq { d, a, b }),
            Operator::RefAsNonNull => {
                let a = self.pop();
                self.emit(Op::NonNull { a });
                let own = self.register(self.stack.len());
                self.push(if a == own {
                    Place::Own
                } else {
                    Place::Local(a)
                });
            }
            Operator::CallRef { type_index } => {
                let i = self.pop();
                let ty = self.module.type_at(type_index);
                let at = self.pop_run(slots(&ty.params));
                self.emit(Op::CallRef { i, at });
                self.push_run(&ty.results);
            }
            Operator::ReturnCallRef { type_index } => {
                let i = self.pop();
                let ty = self.module.type_at(type_index);
                let at = self.pop_run(slots(&ty.params));
                self.emit(Op::TailCallRef { i, at });
                self.after_tail_call(&ty.results);
            }
            Operator::RefTestNonNull { hty } => {
                let i = self.cast(false, hty)?;
                let a = self.pop();
                self.push_op(|d| Op::Is { d, a, i });
            }
            Operator::RefTestNullable { hty } => {
                let i = self.cast(true, hty)?;
                let a = self.pop();
                self.push_op(|d| Op::Is { d, a, i });
            }
            Operator::BrOnNull { relative_depth } => {
                let c = self.top();
                // It does not go along.
                self.stack.pop();
                self.settled = self.stack.len();
                let (taken, not) = (Op::BrIfZero { c, to: 0 }, Op::BrIf { c, to: 0 });
                self.branch_if(taken, not, relative_depth);
                self.push(Place::Own);
            }
            Operator::BrOnNonNull { relative_depth } => {
                let c = self.top();
                let (taken, not) = (Op::BrIf { c, to: 0 }, Op::BrIfZero { c, to: 0 });
                self.branch_if(taken, not, relative_depth);
                self.pop_place();
            }
            Operator::BrOnCast {
                relative_depth,
                to_ref_type: to,
                ..
            } => {
                let c = self.test(to)?;
                let (taken, not) = (Op::BrIf { c, to: 0 }, Op::BrIfZero { c, to: 0 });
                self.branch_if(taken, not, relative_depth);
            }
            Operator::BrOnCastFail {
                relative_depth,
                to_ref_type: to,
                ..
            } => {
                let c = self.test(to)?;
                let (taken, not) = (Op::BrIfZero { c, to: 0 }, Op::BrIf { c, to: 0 });
                self.branch_if(taken, not, relative_depth);
            }
            Operator::Throw { tag_index: tag } => {
                let at = self.pop_run(slots(self.tag_values(tag)));
                self.emit(Op::Throw { at, tag });
                self.unreachable();
            }
            Operator::ThrowRef => {
                let a = self.pop();
                self.emit(Op::ThrowRef { a });
                self.unreachable();
            }
            Operator::Rethrow { relative_depth } => {
                let frame = &self.frames[self.frames.len() - 1 - relative_depth as usize];
                let a = self.register(frame.height);
                self.emit(Op::ThrowRef { a });
                self.unreachable();
            }
            Operator::TryTable { ref try_table } => {
                self.settle();
                self.open(Kind::Try, try_table.ty, None);
                if let Some(frame) = self.frames.last_mut() {
                    frame.clauses.clone_from(&try_table.catches);
                }
            }
            Operator::Try { blockty } => {
                self.settle();
                self.open(Kind::Try, blockty, None);
            }
            Operator::Catch { tag_index } => self.catch(Some(tag_index), true),
            Operator::CatchAll => self.catch(None, true),
            Operator::Delegate { relative_depth } => self.delegate(relative_depth, true),
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn heap_op(&mut self, op: HeapOp, at: Reg) {
        let i = self.heap.len() as u32;
        self.heap.push(op);
        self.emit(Op::Heap { at, i });
    }

    /// The number of a type to cast to.
    fn cast(&mut self, nullable: bool, heap: wasmparser::HeapType) -> Result<u32, Error> {
        let heap = HeapType::of(heap)?;
        self.casts.push(RefType { nullable, heap });
        Ok(self.casts.len() as u32 - 1)
    }

    /// Settles all values, and gives the register of the last.
    fn top(&mut self) -> Reg {
        self.settle();
        self.register(self.stack.len() - 1)
    }

    /// The register after all values, with whether the last of them is of a type.
    fn test(&mut self, to: wasmparser::RefType) -> Result<Reg, Error> {
        let i = self.cast(to.is_nullable(), to.heap_type())?;
        let a = self.top();
        let d = self.register(self.stack.len());
        self.highest = self.highest.max(self.stack.len() + 1);
        self.emit(Op::Is { d, a, i });
        Ok(d)
    }

    // ---- exceptions ----

    fn tag_values(&self, tag: u32) -> &'a [ValType] {
        &self.module.type_at(self.module.tags[tag as usize]).params
    }

    /// The end of a `try_table`, whose frame is off the list: a piece of code for each clause, with
    /// the handler that leads there.
    fn clauses(&mut self, frame: &mut Frame<'a>, reachable: bool) {
        let to = self.here();
        if reachable {
            frame.exits.push(to);
            self.emit(Op::Br { to: 0 });
        }
        let mut catches = Vec::with_capacity(frame.clauses.len());
        for clause in std::mem::take(&mut frame.clauses) {
            use wasmparser::Catch as C;
            let (tag, reference, depth) = match clause {
                C::One { tag, label } => (Some(tag), false, label),
                C::OneRef { tag, label } => (Some(tag), true, label),
                C::All { label } => (None, false, label),
                C::AllRef { label } => (None, true, label),
            };
            self.stack.truncate(frame.height);
            self.settled = frame.height;
            let at = tag.map(|tag| {
                self.push_run(self.tag_values(tag));
                self.register(frame.height)
            });
            let exception = reference.then(|| {
                self.push(Place::Own);
                self.register(self.stack.len() - 1)
            });
            self.settled = self.stack.len();
            let pc = self.here();
            self.jump(depth);
            catches.push(Catch {
                tag,
                at,
                exception,
                pc,
            });
        }
        self.handlers.push(Handler {
            from: frame.start,
            to,
            level: self.frames.len() as u32,
            catches,
            delegate: None,
        });
    }

    /// The end of the body of a `try`, or of one of its clauses, and the start of the next.
    fn catch(&mut self, tag: Option<u32>, reachable: bool) {
        let to = self.here();
        if reachable {
            self.jump(0);
        }
        let level = self.frames.len() - 1;
        let frame = &mut self.frames[level];
        let (height, from) = (frame.height, frame.start);
        frame.kind = Kind::Catch;
        let handlers = &mut self.handlers;
        let handler = *frame.handler.get_or_insert_with(|| {
            handlers.push(Handler {
                from,
                to,
                level: level as u32,
                catches: Vec::new(),
                delegate: None,
            });
            handlers.len() - 1
        });
        self.stack.truncate(height);
        self.settled = height;
        let exception = Some(self.register(height));
        self.push(Place::Own);
        let at = tag.map(|tag| {
            self.push_run(self.tag_values(tag));
            self.register(height + 1)
        });
        self.settled = self.stack.len();
        let pc = self.here();
        self.handlers[handler].catches.push(Catch {
            tag,
            at,
            exception,
            pc,
        });
    }

    fn delegate(&mut self, depth: u32, reachable: bool) {
        let level = self.frames.len() as u32 - 1;
        self.handlers.push(Handler {
            from: self.frames[level as usize].start,
            to: self.here(),
            level,
            catches: Vec::new(),
            delegate: Some(level - 1 - depth),
        });
        self.end(reachable);
    }

    /// The return after a tail call, for a function of the host: that one is called and comes back.
    fn after_tail_call(&mut self, results: &'a [ValType]) {
        self.push_run(results);
        self.leave();
        self.unreachable();
    }

    /// The register of a local, and whether it is a vector.
    fn local(&self, index: u32) -> Result<(Reg, bool), Error> {
        match &self.map {
            Some(map) => Ok(map[index as usize]),
            None => Ok((narrow(index)?, false)),
        }
    }

    fn three(&mut self) -> [Reg; 3] {
        let c = self.pop();
        let b = self.pop();
        let a = self.pop();
        [a, b, c]
    }

    /// `br_table`: the index picks one of a row of branches; one whose values must move goes by a
    /// piece of code of its own.
    fn table(&mut self, targets: &wasmparser::BrTable<'_>) -> Result<(), Error> {
        let i = self.pop();
        self.settle();
        let n = targets.len();
        self.emit(Op::BrTable { i, n });
        let mut depths = Vec::with_capacity(n as usize + 1);
        for depth in targets.targets() {
            depths.push(depth?);
        }
        depths.push(targets.default());
        let outermost = self.frames.len() as u32 - 1;
        let mut detours = Vec::new();
        for &depth in &depths {
            if depth == outermost || self.moves(depth).is_some() {
                detours.push((self.here(), depth));
                self.emit(Op::Br { to: 0 });
            } else {
                self.branch(Op::Br { to: 0 }, depth);
            }
        }
        // One detour per target, whatever number of entries go there.
        detours.sort_by_key(|&(_, depth)| depth);
        let mut made = None;
        for (at, depth) in detours {
            let start = match made {
                Some((last, start)) if last == depth => start,
                _ => {
                    let start = self.here();
                    self.aside(|t| t.jump(depth));
                    made = Some((depth, start));
                    start
                }
            };
            if let Some(to) = self.ops[at as usize].target() {
                *to = start;
            }
        }
        self.unreachable();
        Ok(())
    }
}

fn narrow(index: u32) -> Result<Reg, Error> {
    Reg::try_from(index).map_err(|_| Error::unsupported("index: too many tables or locals"))
}

/// Whether an operation with an immediate works on 64-bit values.
fn is_wide(op: Op) -> bool {
    matches!(
        op,
        Op::I64AddI { .. }
            | Op::I64SubI { .. }
            | Op::I64MulI { .. }
            | Op::I64AndI { .. }
            | Op::I64OrI { .. }
            | Op::I64XorI { .. }
            | Op::I64ShlI { .. }
            | Op::I64ShrSI { .. }
            | Op::I64ShrUI { .. }
            | Op::I64RotlI { .. }
            | Op::I64RotrI { .. }
            | Op::I64EqI { .. }
            | Op::I64NeI { .. }
            | Op::I64LtSI { .. }
            | Op::I64LtUI { .. }
            | Op::I64GtSI { .. }
            | Op::I64GtUI { .. }
            | Op::I64LeSI { .. }
            | Op::I64LeUI { .. }
            | Op::I64GeSI { .. }
            | Op::I64GeUI { .. }
    )
}
