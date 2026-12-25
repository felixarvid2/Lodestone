//! From WebAssembly's stack code to register code ([`Op`]).
//!
//! The function is valid: `Module::new` ran the validator over it. The translator keeps a picture
//! of the stack at each point. What `local.get` and constants push stays a note in the picture
//! until an operation reads it, so most need no instruction; before control flow meets, every
//! value is put in the register that belongs to its place on the stack.
use wasmparser::{BlockType, FunctionBody, Operator};

use crate::{
    code::{Code, Op, Reg, operations},
    module::{Error, FuncType, Module},
};

/// Where a value on the stack is.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    /// In the register of its place.
    Own,
    Local(Reg),
    Const(u64),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Block,
    Loop,
    If,
    Else,
}

struct Frame {
    kind: Kind,
    /// The stack under the block's parameters.
    height: usize,
    params: usize,
    results: usize,
    /// A loop's first operation.
    start: u32,
    /// The branches to the end of the block.
    exits: Vec<u32>,
    /// The branch an `if` takes to its `else`.
    other: Option<u32>,
}

impl Frame {
    fn arity(&self) -> usize {
        if self.kind == Kind::Loop {
            self.params
        } else {
            self.results
        }
    }
}

/// More notes than this on the stack are not worth the searches.
const MAX_NOTES: usize = 64;

struct Translator<'a> {
    module: &'a Module,
    ops: Vec<Op>,
    wide: Vec<u64>,
    stack: Vec<Place>,
    /// Below this the stack holds `Own` places only.
    settled: usize,
    frames: Vec<Frame>,
    locals: usize,
    highest: usize,
    /// The last operation calculated the value on top of the stack, and nothing jumps to after it.
    fresh: bool,
    /// Blocks opened in code that cannot be reached, and whether we are in such code.
    skipping: Option<usize>,
}

pub(crate) fn function(
    module: &Module,
    ty: &FuncType,
    body: &FunctionBody<'_>,
) -> Result<Code, Error> {
    let mut locals = ty.params.len();
    for group in body.get_locals_reader()? {
        locals += group?.0 as usize;
    }
    let mut t = Translator {
        module,
        ops: Vec::new(),
        wide: Vec::new(),
        stack: Vec::new(),
        settled: 0,
        frames: vec![Frame {
            kind: Kind::Block,
            height: 0,
            params: 0,
            results: ty.results.len(),
            start: 0,
            exits: Vec::new(),
            other: None,
        }],
        locals,
        highest: 0,
        fresh: false,
        skipping: None,
    };
    for op in body.get_operators_reader()? {
        t.operator(op?)?;
    }
    // A call puts results where its arguments were, which may be more registers.
    let registers = (t.locals + t.highest).max(ty.results.len());
    if registers > usize::from(Reg::MAX) {
        return Err(Error::unsupported("function: too many registers"));
    }
    Ok(Code {
        ops: t.ops.into(),
        wide: t.wide.into(),
        params: ty.params.len() as u32,
        locals: t.locals as u32,
        registers: registers as u32,
    })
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
                        let off = memarg.offset as u32;
                        self.push_op(|d| Op::$load { d, a, off });
                    })*
                    $(Operator::$store { memarg } => {
                        let v = self.pop();
                        let a = self.pop();
                        self.emit(Op::$store { a, v, off: memarg.offset as u32 });
                    })*
                    _ => return false,
                }
                true
            }
        }
    };
}
operations!(numeric);

/// A constant operand as an immediate, if it is one: the low 32 bits of a 32-bit value, or a
/// 64-bit value that is a sign-extended 32-bit one. `wide` says which kind the operation takes.
fn immediate(value: u64, wide: bool) -> Option<i32> {
    if wide {
        i32::try_from(value.cast_signed()).ok()
    } else {
        Some(value as i32)
    }
}

impl Translator<'_> {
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
            Place::Own => own,
            Place::Local(r) => r,
            Place::Const(v) => {
                self.constant(own, v);
                own
            }
        }
    }

    fn settle_one(&mut self, index: usize) {
        let d = self.register(index);
        match std::mem::replace(&mut self.stack[index], Place::Own) {
            Place::Own => {}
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

    fn push_run(&mut self, n: usize) {
        for _ in 0..n {
            self.push(Place::Own);
        }
    }

    fn write_local(&mut self, local: Reg, keep: bool) {
        // Notes about the old value become copies of it.
        let end = self.stack.len() - 1;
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
        let place = self.pop_place();
        match place {
            Place::Own => {
                let a = self.register(self.stack.len());
                match self.ops.last_mut().filter(|_| fresh).and_then(Op::result) {
                    Some(d) => {
                        *d = local;
                        self.fresh = false;
                    }
                    None => self.emit(Op::Copy { d: local, a }),
                }
            }
            Place::Local(a) if a == local => {}
            Place::Local(a) => self.emit(Op::Copy { d: local, a }),
            Place::Const(v) => self.constant(local, v),
        }
        if keep {
            self.push(Place::Local(local));
        }
    }

    // ---- control flow ----

    fn here(&self) -> u32 {
        self.ops.len() as u32
    }

    fn signature(&self, ty: BlockType) -> (usize, usize) {
        match ty {
            BlockType::Empty => (0, 0),
            BlockType::Type(_) => (0, 1),
            BlockType::FuncType(i) => {
                let ty = &self.module.types[i as usize];
                (ty.params.len(), ty.results.len())
            }
        }
    }

    fn open(&mut self, kind: Kind, ty: BlockType, other: Option<u32>) {
        let (params, results) = self.signature(ty);
        self.frames.push(Frame {
            kind,
            height: self.stack.len() - params,
            params,
            results,
            start: self.here(),
            exits: Vec::new(),
            other,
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
            match self.stack[from + i] {
                Place::Own => {
                    let a = self.register(from + i);
                    self.emit(Op::Copy { d, a });
                }
                Place::Local(a) => self.emit(Op::Copy { d, a }),
                Place::Const(v) => self.constant(d, v),
            }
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
        let height = self.stack.len();
        code(self);
        self.push_run(height - self.stack.len());
        self.settled = height;
        self.fresh = false;
    }

    /// Returns the values on top of the stack.
    fn leave(&mut self) {
        let n = self.frames[0].results;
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
    fn meet(&mut self, height: usize, values: usize) {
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
        if reachable {
            self.settle();
        }
        let Some(frame) = self.frames.pop() else {
            return;
        };
        for at in frame.exits.into_iter().chain(frame.other) {
            self.patch(at);
        }
        self.meet(frame.height, frame.results);
    }

    fn operator(&mut self, op: Operator<'_>) -> Result<(), Error> {
        if let Some(depth) = self.skipping {
            match op {
                Operator::Block { .. } | Operator::Loop { .. } | Operator::If { .. } => {
                    self.skipping = Some(depth + 1);
                }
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
        if self.numeric(&op) {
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
                    let at = self.here();
                    self.emit(branch);
                    if outermost {
                        self.aside(Self::leave);
                    } else {
                        if let Some(moves) = moves {
                            self.move_values(moves);
                        }
                        self.branch(Op::Br { to: 0 }, relative_depth);
                    }
                    self.patch(at);
                    self.settled = self.stack.len();
                    self.fresh = false;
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
                let (params, results) = (ty.params.len(), ty.results.len());
                let at = self.pop_run(params);
                let f = function_index;
                self.emit(Op::Call { at, f });
                self.push_run(results);
            }
            Operator::CallIndirect {
                type_index,
                table_index,
            } => {
                let i = self.pop();
                let ty = &self.module.types[type_index as usize];
                let (params, results) = (ty.params.len(), ty.results.len());
                // `i` may be in the register right after the arguments; none is written over it.
                let at = self.pop_run(params);
                let table = narrow(table_index)?;
                self.emit(Op::CallIndirect {
                    i,
                    at,
                    table,
                    ty: type_index,
                });
                self.push_run(results);
            }
            Operator::Drop => {
                self.pop_place();
                self.fresh = false;
            }
            Operator::Select | Operator::TypedSelect { .. } => {
                let c = self.pop();
                let b = self.pop();
                let a = self.pop();
                self.push_op(|d| Op::Select { d, a, b, c });
            }
            Operator::LocalGet { local_index } => self.push(Place::Local(self.local(local_index)?)),
            Operator::LocalSet { local_index } => {
                let local = self.local(local_index)?;
                self.write_local(local, false);
            }
            Operator::LocalTee { local_index } => {
                let local = self.local(local_index)?;
                self.write_local(local, true);
            }
            Operator::GlobalGet { global_index } => {
                self.push_op(|d| Op::GlobalGet { d, g: global_index });
            }
            Operator::GlobalSet { global_index } => {
                let a = self.pop();
                self.emit(Op::GlobalSet { a, g: global_index });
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
            Operator::MemorySize { .. } => self.push_op(|d| Op::MemorySize { d }),
            Operator::MemoryGrow { .. } => {
                let a = self.pop();
                self.push_op(|d| Op::MemoryGrow { d, a });
            }
            Operator::MemoryFill { .. } => {
                let [d, v, n] = self.three();
                self.emit(Op::MemoryFill { d, v, n });
            }
            Operator::MemoryCopy { .. } => {
                let [d, s, n] = self.three();
                self.emit(Op::MemoryCopy { d, s, n });
            }
            Operator::MemoryInit { data_index, .. } => {
                let [d, s, n] = self.three();
                self.emit(Op::MemoryInit {
                    d,
                    s,
                    n,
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

    fn local(&self, index: u32) -> Result<Reg, Error> {
        narrow(index)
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
