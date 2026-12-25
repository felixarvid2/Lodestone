//! The interpreter.
use crate::{
    Host, Store, Trap,
    code::{Code, Float, Immediate, Op, Slot, div_s, operations, rem, trunc},
    store::{Func, FuncKind, copy_in, copy_within, fill, grow},
};

/// A function's registers are looked at through a window of this many, which any register number
/// is inside, so no access needs a check.
const WINDOW: usize = 1 << 16;
/// Registers of all calls together.
const STACK: usize = 1 << 20;
const MAX_DEPTH: usize = 50_000;
/// Work between two questions to the host: a branch or a call is 1, more is for longer steps.
pub(crate) const TURN: u32 = 1 << 16;

/// A call in progress.
#[derive(Clone, Copy)]
struct Frame {
    func: u32,
    pc: usize,
    base: usize,
}

enum Exit {
    Done,
    /// Host function `id`, with its values in the registers from `at`.
    Call {
        id: u32,
        func: u32,
        at: usize,
        /// The first register the caller does not use.
        top: usize,
    },
}

fn code_of(funcs: &[Func], func: u32) -> Result<(&Code, u32), Trap> {
    match &funcs[func as usize].kind {
        FuncKind::Wasm {
            instance,
            module,
            index,
        } => match module.code(*index as usize) {
            Ok(code) => Ok((code, *instance)),
            Err(_) => Err(Trap::TooLarge),
        },
        FuncKind::Host(_) => Err(Trap::Host),
    }
}

#[inline(always)]
fn window(stack: &mut [u64], base: usize) -> Result<&mut [u64; WINDOW], Trap> {
    stack
        .get_mut(base..)
        .and_then(|rest| rest.first_chunk_mut())
        .ok_or(Trap::StackOverflow)
}

#[inline(always)]
fn chunk<const N: usize>(bytes: &[u8], address: u64, off: u32) -> Result<[u8; N], Trap> {
    let at = (address & 0xffff_ffff) as usize + off as usize;
    bytes
        .get(at..)
        .and_then(|rest| rest.first_chunk())
        .copied()
        .ok_or(Trap::MemoryOutOfBounds)
}

#[inline(always)]
fn put_chunk<const N: usize>(
    bytes: &mut [u8],
    address: u64,
    off: u32,
    value: [u8; N],
) -> Result<(), Trap> {
    let at = (address & 0xffff_ffff) as usize + off as usize;
    *bytes
        .get_mut(at..)
        .and_then(|rest| rest.first_chunk_mut())
        .ok_or(Trap::MemoryOutOfBounds)? = value;
    Ok(())
}

impl Store {
    /// Calls a function with values of its parameters' types, and gives its results.
    pub fn call(&mut self, host: &mut dyn Host, func: u32, args: &[u64]) -> Result<Vec<u64>, Trap> {
        let ty = self.func_type(func);
        let (params, results) = (ty.params.len(), ty.results.len());
        debug_assert_eq!(args.len(), params);
        if let Some(id) = self.host_id(func) {
            let mut values = args.to_vec();
            values.resize(params.max(results), 0);
            host.call(self, id, &mut values)?;
            values.truncate(results);
            return Ok(values);
        }
        if self.stack.is_empty() {
            self.stack = vec![0; STACK + WINDOW];
        }
        let base = self.top;
        let (code, _) = code_of(&self.funcs, func)?;
        let registers = code.registers as usize;
        if base + registers.max(params) > STACK || self.depth >= MAX_DEPTH {
            return Err(Trap::StackOverflow);
        }
        self.stack[base..base + params].copy_from_slice(args);
        let depth = self.depth;
        let result = self.drive(host, func, base);
        self.top = base;
        self.depth = depth;
        result?;
        Ok(self.stack[base..base + results].to_vec())
    }

    /// Runs `func` to its end, between the calls it makes to the host.
    fn drive(&mut self, host: &mut dyn Host, func: u32, base: usize) -> Result<(), Trap> {
        let depth = self.depth;
        let mut frames = Vec::new();
        let mut now = Frame { func, pc: 0, base };
        loop {
            let (code, instance) = code_of(&self.funcs, now.func)?;
            if now.pc == 0 {
                self.stack[now.base + code.params as usize..now.base + code.locals as usize]
                    .fill(0);
            }
            let mut stack = std::mem::take(&mut self.stack);
            let mut memory = self.instances[instance as usize].memory;
            let mut bytes = match memory {
                Some(m) => std::mem::take(&mut self.memories[m as usize].bytes),
                None => Vec::new(),
            };
            let exit = self.burst(
                host,
                &mut frames,
                &mut now,
                &mut stack,
                &mut bytes,
                &mut memory,
                MAX_DEPTH - depth,
            );
            if let Some(m) = memory {
                self.memories[m as usize].bytes = bytes;
            }
            self.stack = stack;
            match exit? {
                Exit::Done => return Ok(()),
                Exit::Call { id, func, at, top } => {
                    let ty = self.func_type(func);
                    let n = ty.params.len().max(ty.results.len());
                    let mut values = [0; 16];
                    let mut many = Vec::new();
                    let values = match values.get_mut(..n) {
                        Some(few) => few,
                        None => {
                            many.resize(n, 0);
                            &mut many[..]
                        }
                    };
                    values.copy_from_slice(&self.stack[at..at + n]);
                    self.top = top;
                    self.depth = depth + frames.len() + 1;
                    host.call(self, id, values)?;
                    self.stack[at..at + n].copy_from_slice(values);
                }
            }
        }
    }
}

macro_rules! interpreter {
    (
        bin { $(($bin:ident, $bin_i:ident, $bin_t:ty, |$ba:ident, $bb:ident| $be:expr),)* }
        cmp { $((
            $cmp:ident, $cmp_i:ident, $br:ident, $br_i:ident, $not:ident, $not_i:ident, $cmp_t:ty,
            |$ca:ident, $cb:ident| $ce:expr
        ),)* }
        fbin { $(($fbin:ident, $fbin_t:ty, |$fa:ident, $fb:ident| $fe:expr),)* }
        trybin { $(($tbin:ident, $tbin_t:ty, |$ta:ident, $tb:ident| $te:expr),)* }
        un { $(($un:ident, $un_t:ty, |$ua:ident| $ue:expr),)* }
        tryun { $(($tun:ident, $tun_t:ty, |$va:ident| $ve:expr),)* }
        load { $(($load:ident, $load_t:ty, |$la:ident| $le:expr),)* }
        store { $(($store:ident, $store_t:ty),)* }
    ) => {
        impl Store {
            /// Runs until the first function returns or one calls the host. `bytes` is the memory
            /// `memory` of the running instance; both change when a call goes to another.
            #[allow(clippy::too_many_arguments, clippy::cast_lossless, clippy::float_cmp)]
            #[allow(clippy::unnecessary_cast)]
            fn burst(
                &mut self,
                host: &mut dyn Host,
                frames: &mut Vec<Frame>,
                now: &mut Frame,
                stack: &mut [u64],
                bytes: &mut Vec<u8>,
                memory: &mut Option<u32>,
                max_depth: usize,
            ) -> Result<Exit, Trap> {
                let Self { funcs, tables, memories, globals, instances, room, turn: left, .. } = self;
                let funcs = &funcs[..];
                let instances = &instances[..];
                let (mut code, id) = code_of(funcs, now.func)?;
                let mut instance = &instances[id as usize];
                let Frame { mut func, mut pc, mut base } = *now;
                let mut ops = &code.ops[..];
                let mut r = window(stack, base)?;
                let mut mem = &mut bytes[..];
                let mut turn = *left;

                /// Goes to `$to`, and asks the host now and then whether to go on.
                macro_rules! jump {
                    ($to:expr) => {{
                        pc = $to as usize;
                        spend!(1);
                    }};
                }
                /// Counts work of the size of `$n` jumps.
                macro_rules! spend {
                    ($n:expr) => {{
                        turn = turn.saturating_sub($n);
                        if turn == 0 {
                            if host.poll() {
                                return Err(Trap::Interrupted);
                            }
                            turn = TURN;
                        }
                    }};
                }
                /// Makes the memory of `$next` the current one.
                macro_rules! switch {
                    ($next:expr) => {{
                        let next = &instances[$next as usize];
                        if !std::ptr::eq(next, instance) {
                            instance = next;
                            if *memory != next.memory {
                                if let Some(m) = *memory {
                                    memories[m as usize].bytes = std::mem::take(bytes);
                                }
                                *memory = next.memory;
                                *bytes = match next.memory {
                                    Some(m) => std::mem::take(&mut memories[m as usize].bytes),
                                    None => Vec::new(),
                                };
                                mem = &mut bytes[..];
                            }
                        }
                    }};
                }
                macro_rules! call {
                    ($callee:expr, $at:expr) => {{
                        let callee: u32 = $callee;
                        let at = base + $at as usize;
                        match &funcs[callee as usize].kind {
                            FuncKind::Wasm { instance: id, module, index } => {
                                frames.push(Frame { func, pc, base });
                                if frames.len() >= max_depth {
                                    return Err(Trap::StackOverflow);
                                }
                                code = match module.code(*index as usize) {
                                    Ok(code) => code,
                                    Err(_) => return Err(Trap::TooLarge),
                                };
                                func = callee;
                                base = at;
                                ops = &code.ops[..];
                                r = window(stack, base)?;
                                for zero in &mut r[code.params as usize..code.locals as usize] {
                                    *zero = 0;
                                }
                                switch!(*id);
                                spend!((code.locals - code.params) as u32 / 64);
                                jump!(0);
                            }
                            FuncKind::Host(id) => {
                                // The host may do nothing that takes notice of the time itself.
                                spend!(32);
                                *left = turn;
                                *now = Frame { func, pc, base };
                                return Ok(Exit::Call {
                                    id: *id,
                                    func: callee,
                                    at,
                                    top: base + code.registers as usize,
                                });
                            }
                        }
                    }};
                }
                macro_rules! leave {
                    () => {{
                        let Some(frame) = frames.pop() else {
                            *left = turn;
                            return Ok(Exit::Done);
                        };
                        Frame { func, pc, base } = frame;
                        let (caller, id) = code_of(funcs, func)?;
                        code = caller;
                        ops = &code.ops[..];
                        r = window(stack, base)?;
                        switch!(id);
                    }};
                }
                macro_rules! get {
                    ($reg:expr) => {
                        Slot::get(r[$reg as usize])
                    };
                }
                macro_rules! set {
                    ($reg:expr, $value:expr) => {
                        r[$reg as usize] = Slot::put($value)
                    };
                }

                loop {
                    let op = ops[pc];
                    pc += 1;
                    match op {
                        $(
                            Op::$bin { d, a, b } => {
                                let ($ba, $bb): ($bin_t, $bin_t) = (get!(a), get!(b));
                                set!(d, $be);
                            }
                            Op::$bin_i { d, a, b } => {
                                let ($ba, $bb): ($bin_t, $bin_t) = (get!(a), Immediate::of(b));
                                set!(d, $be);
                            }
                        )*
                        $(
                            Op::$cmp { d, a, b } => {
                                let ($ca, $cb): ($cmp_t, $cmp_t) = (get!(a), get!(b));
                                set!(d, $ce);
                            }
                            Op::$cmp_i { d, a, b } => {
                                let ($ca, $cb): ($cmp_t, $cmp_t) = (get!(a), Immediate::of(b));
                                set!(d, $ce);
                            }
                            Op::$br { a, b, to } => {
                                let ($ca, $cb): ($cmp_t, $cmp_t) = (get!(a), get!(b));
                                if $ce {
                                    jump!(to);
                                }
                            }
                            Op::$br_i { a, b, to } => {
                                let ($ca, $cb): ($cmp_t, $cmp_t) = (get!(a), Immediate::of(b));
                                if $ce {
                                    jump!(to);
                                }
                            }
                        )*
                        $(Op::$fbin { d, a, b } => {
                            let ($fa, $fb): ($fbin_t, $fbin_t) = (get!(a), get!(b));
                            set!(d, $fe);
                        })*
                        $(Op::$tbin { d, a, b } => {
                            let ($ta, $tb): ($tbin_t, $tbin_t) = (get!(a), get!(b));
                            set!(d, $te?);
                        })*
                        $(Op::$un { d, a } => {
                            let $ua: $un_t = get!(a);
                            set!(d, $ue);
                        })*
                        $(Op::$tun { d, a } => {
                            let $va: $tun_t = get!(a);
                            set!(d, $ve?);
                        })*
                        $(Op::$load { d, a, off } => {
                            let $la = <$load_t>::from_le_bytes(chunk(mem, r[a as usize], off)?);
                            set!(d, $le);
                        })*
                        $(Op::$store { a, v, off } => {
                            let value = (r[v as usize] as $store_t).to_le_bytes();
                            put_chunk(mem, r[a as usize], off, value)?;
                        })*
                        Op::Copy { d, a } => r[d as usize] = r[a as usize],
                        Op::Const { d, v } => set!(d, i64::from(v)),
                        Op::ConstWide { d, i } => r[d as usize] = code.wide[i as usize],
                        Op::Select { d, a, b, c } => {
                            let from = if r[c as usize] != 0 { a } else { b };
                            r[d as usize] = r[from as usize];
                        }
                        Op::Br { to } => jump!(to),
                        Op::BrIf { c, to } => {
                            if r[c as usize] != 0 {
                                jump!(to);
                            }
                        }
                        Op::BrIfZero { c, to } => {
                            if r[c as usize] == 0 {
                                jump!(to);
                            }
                        }
                        Op::BrTable { i, n } => {
                            let i: u32 = get!(i);
                            pc += i.min(n) as usize;
                        }
                        Op::Call { at, f } => call!(instance.funcs[f as usize], at),
                        Op::CallIndirect { i, at, table, ty } => {
                            let i: u32 = get!(i);
                            let table = &tables[instance.tables[table as usize] as usize];
                            let callee = *table
                                .elements
                                .get(i as usize)
                                .ok_or(Trap::UndefinedElement)?;
                            let callee =
                                callee.checked_sub(1).ok_or(Trap::UninitializedElement)? as u32;
                            if funcs[callee as usize].ty != instance.types[ty as usize] {
                                return Err(Trap::SignatureMismatch);
                            }
                            call!(callee, at);
                        }
                        Op::Return => leave!(),
                        Op::ReturnOne { a } => {
                            r[0] = r[a as usize];
                            leave!();
                        }
                        Op::ReturnMany { from, n } => {
                            r.copy_within(from as usize..from as usize + n as usize, 0);
                            leave!();
                        }
                        Op::GlobalGet { d, g } => {
                            let global = instance.globals[g as usize];
                            r[d as usize] = globals[global as usize].value;
                        }
                        Op::GlobalSet { a, g } => {
                            let global = instance.globals[g as usize];
                            globals[global as usize].value = r[a as usize];
                        }
                        Op::Unreachable => return Err(Trap::Unreachable),
                        Op::RefFunc { d, f } => {
                            set!(d, u64::from(instance.funcs[f as usize]) + 1);
                        }
                        Op::MemorySize { d } => set!(d, (mem.len() / crate::PAGE) as u32),
                        Op::MemoryGrow { d, a } => {
                            let pages: u32 = get!(a);
                            let current = memory.map(|m| &mut memories[m as usize]);
                            let before = current.and_then(|current| {
                                let before = grow(bytes, current.max, room, pages)?;
                                current.grown = true;
                                Some(before)
                            });
                            mem = &mut bytes[..];
                            set!(d, before.unwrap_or(u32::MAX));
                        }
                        Op::MemoryFill { d, v, n } => {
                            let value: u32 = get!(v);
                            fill(mem, get!(d), value as u8, get!(n))
                                .ok_or(Trap::MemoryOutOfBounds)?;
                            spend!(<u32 as Slot>::get(r[n as usize]) / 1024);
                        }
                        Op::MemoryCopy { d, s, n } => {
                            copy_within(mem, get!(d), get!(s), get!(n))
                                .ok_or(Trap::MemoryOutOfBounds)?;
                            spend!(<u32 as Slot>::get(r[n as usize]) / 1024);
                        }
                        Op::MemoryInit { d, s, n, data } => {
                            let dropped = instance.dropped_data.borrow()[data as usize];
                            let module = &instance.module;
                            let source = if dropped {
                                &[]
                            } else {
                                &module.bytes[module.data[data as usize].bytes.clone()]
                            };
                            copy_in(mem, source, get!(d), get!(s), get!(n))
                                .ok_or(Trap::MemoryOutOfBounds)?;
                            spend!(<u32 as Slot>::get(r[n as usize]) / 1024);
                        }
                        Op::DataDrop { data } => {
                            instance.dropped_data.borrow_mut()[data as usize] = true;
                        }
                        Op::TableGet { d, i, table } => {
                            let i: u32 = get!(i);
                            let table = &tables[instance.tables[table as usize] as usize];
                            r[d as usize] = *table
                                .elements
                                .get(i as usize)
                                .ok_or(Trap::TableOutOfBounds)?;
                        }
                        Op::TableSet { i, v, table } => {
                            let i: u32 = get!(i);
                            let table = &mut tables[instance.tables[table as usize] as usize];
                            *table
                                .elements
                                .get_mut(i as usize)
                                .ok_or(Trap::TableOutOfBounds)? = r[v as usize];
                        }
                        Op::TableSize { d, table } => {
                            let table = &tables[instance.tables[table as usize] as usize];
                            set!(d, table.elements.len() as u32);
                        }
                        Op::TableGrow { d, v, n, table } => {
                            let table = &mut tables[instance.tables[table as usize] as usize];
                            let before = table.grow(get!(n), r[v as usize]);
                            set!(d, before.unwrap_or(u32::MAX));
                        }
                        Op::TableFill { i, v, n, table } => {
                            let table = &mut tables[instance.tables[table as usize] as usize];
                            fill(&mut table.elements, get!(i), r[v as usize], get!(n))
                                .ok_or(Trap::TableOutOfBounds)?;
                            spend!(<u32 as Slot>::get(r[n as usize]) / 128);
                        }
                        Op::TableCopy { at, dst, src } => {
                            let (to, from, n): (u32, u32, u32) =
                                (get!(at), get!(at + 1), get!(at + 2));
                            let dst = instance.tables[dst as usize] as usize;
                            let src = instance.tables[src as usize] as usize;
                            if dst == src {
                                copy_within(&mut tables[dst].elements, to, from, n)
                            } else {
                                let source = std::mem::take(&mut tables[src].elements);
                                let copied =
                                    copy_in(&mut tables[dst].elements, &source, to, from, n);
                                tables[src].elements = source;
                                copied
                            }
                            .ok_or(Trap::TableOutOfBounds)?;
                            spend!(n / 128);
                        }
                        Op::TableInit { at, table, elem } => {
                            let (to, from, n): (u32, u32, u32) =
                                (get!(at), get!(at + 1), get!(at + 2));
                            let table = &mut tables[instance.tables[table as usize] as usize];
                            let source = &instance.elements.borrow()[elem as usize];
                            copy_in(&mut table.elements, source, to, from, n)
                                .ok_or(Trap::TableOutOfBounds)?;
                            spend!(n / 128);
                        }
                        Op::ElemDrop { elem } => {
                            instance.elements.borrow_mut()[elem as usize] = Box::default();
                        }
                    }
                }
            }
        }
    };
}
operations!(interpreter);
