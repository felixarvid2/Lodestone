//! The interpreter.
use crate::{
    Host, Store, Trap,
    code::{Code, Far, Float, Immediate, Op, Reg, Slot, div_s, operations, rem, trunc},
    heap::{Data, Env},
    simd::shuffle,
    store::{Func, FuncKind, copy_in, copy_within, fill, grow, roots},
    types::slots,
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
    /// An exception, by its reference.
    Throw(u64),
}

/// What growing gives that fails.
fn minus_one(wide: bool) -> u64 {
    if wide { u64::MAX } else { u64::from(u32::MAX) }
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
fn address(address: u64, off: u32) -> usize {
    (address & 0xffff_ffff) as usize + off as usize
}

#[inline(always)]
fn chunk<const N: usize>(bytes: &[u8], at: usize) -> Result<[u8; N], Trap> {
    bytes
        .get(at..)
        .and_then(|rest| rest.first_chunk())
        .copied()
        .ok_or(Trap::MemoryOutOfBounds)
}

#[inline(always)]
fn put_chunk<const N: usize>(bytes: &mut [u8], at: usize, value: [u8; N]) -> Result<(), Trap> {
    *bytes
        .get_mut(at..)
        .and_then(|rest| rest.first_chunk_mut())
        .ok_or(Trap::MemoryOutOfBounds)? = value;
    Ok(())
}

/// The vector in register `at` and the one after it. A function has no register so high that the
/// mask changes it.
#[inline(always)]
fn vector(r: &[u64; WINDOW], at: Reg) -> u128 {
    let at = usize::from(at);
    u128::from(r[at]) | u128::from(r[(at + 1) & (WINDOW - 1)]) << 64
}

#[inline(always)]
fn put_vector(r: &mut [u64; WINDOW], at: Reg, value: u128) {
    let at = usize::from(at);
    r[at] = value as u64;
    r[(at + 1) & (WINDOW - 1)] = (value >> 64) as u64;
}

impl Far {
    /// Where register `base` and the offset are in the memory.
    fn at(&self, base: u64) -> Result<usize, Trap> {
        let base = if self.wide { base } else { base & 0xffff_ffff };
        base.checked_add(self.offset)
            .and_then(|at| usize::try_from(at).ok())
            .ok_or(Trap::MemoryOutOfBounds)
    }
}

impl Store {
    /// Calls a function with values of its parameters' types, and gives its results. A `v128` is
    /// two values, the low half first.
    pub fn call(&mut self, host: &mut dyn Host, func: u32, args: &[u64]) -> Result<Vec<u64>, Trap> {
        let ty = self.func_type(func);
        let (params, results) = (slots(&ty.params), slots(&ty.results));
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
                    let n = slots(&ty.params).max(slots(&ty.results));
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
                    match host.call(self, id, values) {
                        Ok(()) => self.stack[at..at + n].copy_from_slice(values),
                        Err(Trap::Exception(value)) => {
                            self.unwind(value, &mut frames, &mut now)?;
                        }
                        Err(trap) => return Err(trap),
                    }
                }
                Exit::Throw(value) => self.unwind(value, &mut frames, &mut now)?,
            }
        }
    }

    /// Goes to the innermost handler of the exception `value`, or fails with it.
    #[cold]
    fn unwind(&mut self, value: u64, frames: &mut Vec<Frame>, now: &mut Frame) -> Result<(), Trap> {
        let (tag, values) = self.heap.exception(value).ok_or(Trap::NullException)?;
        loop {
            let (code, instance) = code_of(&self.funcs, now.func)?;
            let tags = &self.instances[instance as usize].tags;
            let mut level = u32::MAX;
            for handler in &code.handlers {
                // The operation that threw is the one before `pc`.
                let inside = (handler.from as usize) < now.pc && now.pc <= handler.to as usize;
                if !inside || handler.level > level {
                    continue;
                }
                let catch = handler
                    .catches
                    .iter()
                    .find(|catch| catch.tag.is_none_or(|t| tags[t as usize] == tag));
                if let Some(catch) = catch {
                    if let Some(at) = catch.at {
                        let at = now.base + usize::from(at);
                        self.stack[at..at + values.len()].copy_from_slice(values);
                    }
                    if let Some(at) = catch.exception {
                        self.stack[now.base + usize::from(at)] = value;
                    }
                    now.pc = catch.pc as usize;
                    return Ok(());
                }
                level = handler.delegate.unwrap_or(level);
            }
            *now = frames.pop().ok_or(Trap::Exception(value))?;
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
                let Self {
                    funcs, tables, memories, globals, instances, room, turn: left, types, heap, tags,
                    ..
                } = self;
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
                /// Gives the frame of the running function to `$callee`.
                macro_rules! tail_call {
                    ($callee:expr, $at:expr) => {{
                        let callee: u32 = $callee;
                        match &funcs[callee as usize].kind {
                            FuncKind::Wasm { instance: id, module, index } => {
                                code = match module.code(*index as usize) {
                                    Ok(code) => code,
                                    Err(_) => return Err(Trap::TooLarge),
                                };
                                func = callee;
                                ops = &code.ops[..];
                                let at = $at as usize;
                                r.copy_within(at..at + code.params as usize, 0);
                                for zero in &mut r[code.params as usize..code.locals as usize] {
                                    *zero = 0;
                                }
                                switch!(*id);
                                spend!((code.locals - code.params) as u32 / 64);
                                jump!(0);
                            }
                            FuncKind::Host(_) => call!(callee, $at),
                        }
                    }};
                }
                /// The function of an indirect call, which must have the type.
                macro_rules! element {
                    ($i:expr, $table:expr, $ty:expr) => {{
                        let table = &tables[instance.tables[$table as usize] as usize];
                        let callee = usize::try_from(r[$i as usize])
                            .ok()
                            .and_then(|i| table.elements.get(i))
                            .ok_or(Trap::UndefinedElement)?;
                        let callee =
                            callee.checked_sub(1).ok_or(Trap::UninitializedElement)? as u32;
                        let (has, wanted) =
                            (funcs[callee as usize].ty, instance.types[$ty as usize]);
                        if has != wanted && !types.is_sub(has, wanted) {
                            return Err(Trap::SignatureMismatch);
                        }
                        callee
                    }};
                }
                /// The function that register `$i` refers to.
                macro_rules! referred {
                    ($i:expr) => {
                        r[$i as usize].checked_sub(1).ok_or(Trap::NullFunction)? as u32
                    };
                }
                /// Leaves with an exception, for `unwind`.
                macro_rules! throw {
                    ($value:expr) => {{
                        let value = $value;
                        *left = turn;
                        *now = Frame { func, pc, base };
                        return Ok(Exit::Throw(value));
                    }};
                }
                /// Frees objects if there are many.
                macro_rules! make_room {
                    () => {
                        if heap.is_full() {
                            let used = stack[..base + code.registers as usize].iter().copied();
                            heap.collect(types, used.chain(roots(tables, globals, instances)));
                            r = window(stack, base)?;
                            spend!(1 << 12);
                        }
                    };
                }
                /// The bytes of memory `$m` of the instance, which may be the current one.
                macro_rules! memory {
                    ($m:expr) => {{
                        let m = instance.memories[$m as usize];
                        if Some(m) == *memory {
                            &mut *mem
                        } else {
                            &mut memories[m as usize].bytes[..]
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
                            let $la = <$load_t>::from_le_bytes(chunk(mem, address(r[a as usize], off))?);
                            set!(d, $le);
                        })*
                        $(Op::$store { a, v, off } => {
                            let value = (r[v as usize] as $store_t).to_le_bytes();
                            put_chunk(mem, address(r[a as usize], off), value)?;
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
                            let callee = element!(i, table, ty);
                            call!(callee, at);
                        }
                        Op::TailCall { at, f } => tail_call!(instance.funcs[f as usize], at),
                        Op::TailCallIndirect { i, at, table, ty } => {
                            let callee = element!(i, table, ty);
                            tail_call!(callee, at);
                        }
                        Op::CallRef { i, at } => {
                            let callee = referred!(i);
                            call!(callee, at);
                        }
                        Op::TailCallRef { i, at } => {
                            let callee = referred!(i);
                            tail_call!(callee, at);
                        }
                        Op::Throw { at, tag } => {
                            make_room!();
                            let tag = instance.tags[tag as usize];
                            let n = slots(&types.get(tags[tag as usize]).func().params);
                            let values = &r[at as usize..at as usize + n];
                            throw!(heap.add(tag, Data::Exception(values.into()))?);
                        }
                        Op::ThrowRef { a } => throw!(r[a as usize]),
                        Op::NonNull { a } => {
                            if r[a as usize] == 0 {
                                return Err(Trap::NullReference);
                            }
                        }
                        Op::Is { d, a, i } => {
                            let env = Env {
                                types,
                                funcs,
                                ids: &instance.types,
                                instance: Some(instance),
                            };
                            let ty = code.casts[i as usize].resolve(&instance.types);
                            set!(d, env.is(heap, r[a as usize], ty));
                        }
                        Op::Heap { at, i } => {
                            let op = code.heap[i as usize];
                            if op.allocates() {
                                make_room!();
                            }
                            let env = Env {
                                types,
                                funcs,
                                ids: &instance.types,
                                instance: Some(instance),
                            };
                            let mut done = op.run(&env, heap, &mut r[at as usize..]);
                            if done == Err(Trap::OutOfMemory) {
                                // There may be garbage. The operands are as they were.
                                make_room!();
                                done = op.run(&env, heap, &mut r[at as usize..]);
                            }
                            spend!(done?);
                        }
                        Op::Far { i } => {
                            let far = &code.far[i as usize];
                            access(ops[pc], far, memory!(far.memory), r)?;
                            pc += 1;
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
                        Op::MemorySize { d, m } => {
                            set!(d, (memory!(m).len() / crate::PAGE) as u64);
                        }
                        Op::MemoryGrow { d, a, m } => {
                            let pages: u64 = get!(a);
                            let m = instance.memories[m as usize];
                            let grown = &mut memories[m as usize];
                            let before = if Some(m) == *memory {
                                let before = grow(bytes, grown.max, room, pages);
                                mem = &mut bytes[..];
                                before
                            } else {
                                grow(&mut grown.bytes, grown.max, room, pages)
                            };
                            grown.grown |= before.is_some();
                            set!(d, before.unwrap_or(minus_one(grown.wide)));
                        }
                        Op::MemoryFill { d, v, n, m } => {
                            let value: u32 = get!(v);
                            let n: u64 = get!(n);
                            fill(memory!(m), get!(d), value as u8, n)
                                .ok_or(Trap::MemoryOutOfBounds)?;
                            spend!((n / 1024) as u32);
                        }
                        Op::MemoryCopy { d, s, n, to, from } => {
                            let n: u64 = get!(n);
                            let (d, s) = (get!(d), get!(s));
                            let source = instance.memories[from as usize];
                            if instance.memories[to as usize] == source {
                                copy_within(memory!(to), d, s, n)
                            } else if Some(source) == *memory {
                                let target = instance.memories[to as usize];
                                copy_in(&mut memories[target as usize].bytes, mem, d, s, n)
                            } else {
                                let bytes = std::mem::take(&mut memories[source as usize].bytes);
                                let copied = copy_in(memory!(to), &bytes, d, s, n);
                                memories[source as usize].bytes = bytes;
                                copied
                            }
                            .ok_or(Trap::MemoryOutOfBounds)?;
                            spend!((n / 1024) as u32);
                        }
                        Op::MemoryInit { at, m, data } => {
                            let (d, s, n): (u64, u64, u64) =
                                (get!(at), get!(at + 1), get!(at + 2));
                            let dropped = instance.dropped_data.borrow()[data as usize];
                            let module = &instance.module;
                            let source = if dropped {
                                &[]
                            } else {
                                &module.bytes[module.data[data as usize].bytes.clone()]
                            };
                            copy_in(memory!(m), source, d, s, n).ok_or(Trap::MemoryOutOfBounds)?;
                            spend!((n / 1024) as u32);
                        }
                        Op::DataDrop { data } => {
                            instance.dropped_data.borrow_mut()[data as usize] = true;
                        }
                        Op::TableGet { d, i, table } => {
                            let i: u64 = get!(i);
                            let table = &tables[instance.tables[table as usize] as usize];
                            r[d as usize] = *usize::try_from(i)
                                .ok()
                                .and_then(|i| table.elements.get(i))
                                .ok_or(Trap::TableOutOfBounds)?;
                        }
                        Op::TableSet { i, v, table } => {
                            let i: u64 = get!(i);
                            let table = &mut tables[instance.tables[table as usize] as usize];
                            *usize::try_from(i)
                                .ok()
                                .and_then(|i| table.elements.get_mut(i))
                                .ok_or(Trap::TableOutOfBounds)? = r[v as usize];
                        }
                        Op::TableSize { d, table } => {
                            let table = &tables[instance.tables[table as usize] as usize];
                            set!(d, table.elements.len() as u64);
                        }
                        Op::TableGrow { d, v, n, table } => {
                            let table = &mut tables[instance.tables[table as usize] as usize];
                            let before = table.grow(get!(n), r[v as usize]);
                            set!(d, before.unwrap_or(minus_one(table.wide)));
                        }
                        Op::TableFill { i, v, n, table } => {
                            let table = &mut tables[instance.tables[table as usize] as usize];
                            let n: u64 = get!(n);
                            fill(&mut table.elements, get!(i), r[v as usize], n)
                                .ok_or(Trap::TableOutOfBounds)?;
                            spend!((n / 128) as u32);
                        }
                        Op::TableCopy { at, dst, src } => {
                            let (to, from, n): (u64, u64, u64) =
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
                            spend!((n / 128) as u32);
                        }
                        Op::TableInit { at, table, elem } => {
                            let (to, from, n): (u64, u64, u64) =
                                (get!(at), get!(at + 1), get!(at + 2));
                            let table = &mut tables[instance.tables[table as usize] as usize];
                            let source = &instance.elements.borrow()[elem as usize];
                            copy_in(&mut table.elements, source, to, from, n)
                                .ok_or(Trap::TableOutOfBounds)?;
                            spend!((n / 128) as u32);
                        }
                        Op::ElemDrop { elem } => {
                            instance.elements.borrow_mut()[elem as usize] = Box::default();
                        }
                        Op::CopyVector { d, a } => put_vector(r, d, vector(r, a)),
                        Op::SelectVector { d, a, b, c } => {
                            let from = if r[c as usize] != 0 { a } else { b };
                            put_vector(r, d, vector(r, from));
                        }
                        Op::GetVector { d, g } => {
                            let global = &globals[instance.globals[g as usize] as usize];
                            let value = u128::from(global.value) | u128::from(global.high) << 64;
                            put_vector(r, d, value);
                        }
                        Op::SetVector { a, g } => {
                            let global = &mut globals[instance.globals[g as usize] as usize];
                            let value = vector(r, a);
                            (global.value, global.high) = (value as u64, (value >> 64) as u64);
                        }
                        Op::Vector1 { d, a, op } => put_vector(r, d, op.run(vector(r, a))),
                        Op::Vector2 { d, a, b, op } => {
                            put_vector(r, d, op.run(vector(r, a), vector(r, b)));
                        }
                        Op::Vector3 { d, a, b, c, op } => {
                            put_vector(r, d, op.run(vector(r, a), vector(r, b), vector(r, c)));
                        }
                        Op::Shuffle { d, a, b, i } => {
                            let i = i as usize;
                            let lanes = u128::from(code.wide[i]) | u128::from(code.wide[i + 1]) << 64;
                            put_vector(r, d, shuffle(vector(r, a), vector(r, b), lanes));
                        }
                        Op::Test { d, a, op } => r[d as usize] = op.run(vector(r, a)) as u64,
                        Op::Extract { d, a, lane, op } => {
                            r[d as usize] = op.run(vector(r, a), 0, lane) as u64;
                        }
                        Op::Replace { d, a, v, lane, op } => {
                            put_vector(r, d, op.run(vector(r, a), r[v as usize], lane));
                        }
                        Op::LoadVector { d, a, off } => {
                            let bytes = chunk(mem, address(r[a as usize], off))?;
                            put_vector(r, d, u128::from_le_bytes(bytes));
                        }
                        Op::StoreVector { a, v, off } => {
                            let value = vector(r, v).to_le_bytes();
                            put_chunk(mem, address(r[a as usize], off), value)?;
                        }
                        Op::LoadLanes { d, a, off, op } => {
                            put_vector(r, d, op.run(mem, address(r[a as usize], off))?);
                        }
                        Op::LoadLane { d, at, off, part } => {
                            let from = address(r[at as usize], off);
                            put_vector(r, d, part.load(vector(r, at + 1), mem, from)?);
                        }
                        Op::StoreLane { a, v, off, part } => {
                            part.store(vector(r, v), mem, address(r[a as usize], off))?;
                        }
                    }
                }
            }
        }

        /// The access `op`, but at another place than it says.
        #[cold]
        #[inline(never)]
        #[allow(clippy::cast_lossless, clippy::unnecessary_cast)]
        fn access(
            op: Op,
            far: &Far,
            bytes: &mut [u8],
            r: &mut [u64; WINDOW],
        ) -> Result<(), Trap> {
            match op {
                $(Op::$load { d, a, .. } => {
                    let $la = <$load_t>::from_le_bytes(chunk(bytes, far.at(r[a as usize])?)?);
                    r[d as usize] = Slot::put($le);
                })*
                $(Op::$store { a, v, .. } => {
                    let value = (r[v as usize] as $store_t).to_le_bytes();
                    put_chunk(bytes, far.at(r[a as usize])?, value)?;
                })*
                Op::LoadVector { d, a, .. } => {
                    let value = chunk(bytes, far.at(r[a as usize])?)?;
                    put_vector(r, d, u128::from_le_bytes(value));
                }
                Op::StoreVector { a, v, .. } => {
                    let value = vector(r, v).to_le_bytes();
                    put_chunk(bytes, far.at(r[a as usize])?, value)?;
                }
                Op::LoadLanes { d, a, op, .. } => {
                    put_vector(r, d, op.run(bytes, far.at(r[a as usize])?)?);
                }
                Op::LoadLane { d, at, part, .. } => {
                    let from = far.at(r[at as usize])?;
                    put_vector(r, d, part.load(vector(r, at + 1), bytes, from)?);
                }
                Op::StoreLane { a, v, part, .. } => {
                    part.store(vector(r, v), bytes, far.at(r[a as usize])?)?;
                }
                // The translator puts one of those after it.
                _ => return Err(Trap::Unreachable),
            }
            Ok(())
        }
    };
}
operations!(interpreter);
