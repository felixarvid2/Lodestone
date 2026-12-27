//! The code functions are translated to.
//!
//! A function has registers: its parameters, its locals, then a place for each value that can be
//! on the WebAssembly stack. An [`Op`] names the registers it reads and writes, so the many
//! `local.get` and `local.set` instructions mostly disappear in translation.
use crate::{
    heap::HeapOp,
    simd::{Bin, Lane, Load, Part, Ter, Un},
    trap::Trap,
    types::RefType,
};

/// A register of the running function.
pub(crate) type Reg = u16;

/// What a register holds, or part of it: registers are 64 bits, and a narrower value has zeros
/// above it.
pub(crate) trait Slot: Copy {
    fn get(bits: u64) -> Self;
    fn put(self) -> u64;
}

macro_rules! slots {
    ($(($ty:ty, |$bits:ident| $get:expr, |$value:ident| $put:expr)),* $(,)?) => {
        $(impl Slot for $ty {
            #[inline(always)]
            #[allow(clippy::cast_lossless, clippy::redundant_closure_call)]
            fn get($bits: u64) -> Self {
                $get
            }
            #[inline(always)]
            fn put(self) -> u64 {
                let $value = self;
                $put
            }
        })*
    };
}

slots! {
    (u32, |b| b as u32, |v| u64::from(v)),
    (i32, |b| b as i32, |v| u64::from(v.cast_unsigned())),
    (u64, |b| b, |v| v),
    (i64, |b| b as i64, |v| v.cast_unsigned()),
    (f32, |b| f32::from_bits(b as u32), |v| u64::from(v.to_bits())),
    (f64, |b| f64::from_bits(b), |v| v.to_bits()),
    (bool, |b| b != 0, |v| u64::from(v)),
}

/// An operand that is part of the instruction: 32 bits, sign-extended for 64-bit operations.
pub(crate) trait Immediate {
    fn of(value: i32) -> Self;
}

impl Immediate for i32 {
    #[inline(always)]
    fn of(value: i32) -> Self {
        value
    }
}
impl Immediate for u32 {
    #[inline(always)]
    fn of(value: i32) -> Self {
        value.cast_unsigned()
    }
}
impl Immediate for i64 {
    #[inline(always)]
    fn of(value: i32) -> Self {
        i64::from(value)
    }
}
impl Immediate for u64 {
    #[inline(always)]
    fn of(value: i32) -> Self {
        i64::from(value).cast_unsigned()
    }
}

/// What WebAssembly has otherwise than Rust: `min` and `max` are NaN if either is, with -0 below
/// 0, and rounding gives no signalling NaN.
pub(crate) trait Float {
    fn quiet(self) -> Self;
    fn minimum_of(a: Self, b: Self) -> Self;
    fn maximum_of(a: Self, b: Self) -> Self;
}

macro_rules! float {
    ($ty:ty) => {
        impl Float for $ty {
            #[inline]
            fn quiet(self) -> Self {
                if self.is_nan() {
                    Self::from_bits(self.to_bits() | 1 << (<$ty>::MANTISSA_DIGITS - 2))
                } else {
                    self
                }
            }
            #[inline]
            fn minimum_of(a: Self, b: Self) -> Self {
                if a < b {
                    a
                } else if b < a {
                    b
                } else if a == b {
                    Self::from_bits(a.to_bits() | b.to_bits())
                } else {
                    a + b
                }
            }
            #[inline]
            fn maximum_of(a: Self, b: Self) -> Self {
                if a > b {
                    a
                } else if b > a {
                    b
                } else if a == b {
                    Self::from_bits(a.to_bits() & b.to_bits())
                } else {
                    a + b
                }
            }
        }
    };
}
float!(f32);
float!(f64);

#[inline]
pub(crate) fn div_s<T>(by_zero: bool, quotient: Option<T>) -> Result<T, Trap> {
    quotient.ok_or(if by_zero {
        Trap::DivideByZero
    } else {
        Trap::IntegerOverflow
    })
}

#[inline]
pub(crate) fn rem<T>(by_zero: bool, remainder: T) -> Result<T, Trap> {
    if by_zero {
        Err(Trap::DivideByZero)
    } else {
        Ok(remainder)
    }
}

#[inline]
pub(crate) fn trunc<T>(nan: bool, in_range: bool, value: T) -> Result<T, Trap> {
    if in_range {
        Ok(value)
    } else if nan {
        Err(Trap::InvalidConversion)
    } else {
        Err(Trap::IntegerOverflow)
    }
}

/// The operations that only calculate, or move between a register and the memory:
/// - `bin`: name, name with an immediate operand, operand type, meaning;
/// - `cmp`: the same, the branches that compare, and the opposite comparisons;
/// - `fbin`, `trybin`: without immediates, the second kind can trap;
/// - `un`, `tryun`: one operand;
/// - `load`, `store`: what is in the memory.
macro_rules! operations {
    ($use:ident) => {
        $use! {
            bin {
                (I32Add, I32AddI, i32, |a, b| a.wrapping_add(b)),
                (I32Sub, I32SubI, i32, |a, b| a.wrapping_sub(b)),
                (I32Mul, I32MulI, i32, |a, b| a.wrapping_mul(b)),
                (I32And, I32AndI, u32, |a, b| a & b),
                (I32Or, I32OrI, u32, |a, b| a | b),
                (I32Xor, I32XorI, u32, |a, b| a ^ b),
                (I32Shl, I32ShlI, u32, |a, b| a.wrapping_shl(b)),
                (I32ShrS, I32ShrSI, i32, |a, b| a.wrapping_shr(b as u32)),
                (I32ShrU, I32ShrUI, u32, |a, b| a.wrapping_shr(b)),
                (I32Rotl, I32RotlI, u32, |a, b| a.rotate_left(b & 31)),
                (I32Rotr, I32RotrI, u32, |a, b| a.rotate_right(b & 31)),
                (I64Add, I64AddI, i64, |a, b| a.wrapping_add(b)),
                (I64Sub, I64SubI, i64, |a, b| a.wrapping_sub(b)),
                (I64Mul, I64MulI, i64, |a, b| a.wrapping_mul(b)),
                (I64And, I64AndI, u64, |a, b| a & b),
                (I64Or, I64OrI, u64, |a, b| a | b),
                (I64Xor, I64XorI, u64, |a, b| a ^ b),
                (I64Shl, I64ShlI, u64, |a, b| a.wrapping_shl(b as u32)),
                (I64ShrS, I64ShrSI, i64, |a, b| a.wrapping_shr(b as u32)),
                (I64ShrU, I64ShrUI, u64, |a, b| a.wrapping_shr(b as u32)),
                (I64Rotl, I64RotlI, u64, |a, b| a.rotate_left((b & 63) as u32)),
                (I64Rotr, I64RotrI, u64, |a, b| a.rotate_right((b & 63) as u32)),
            }
            cmp {
                (I32Eq, I32EqI, BrI32Eq, BrI32EqI, I32Ne, I32NeI, u32, |a, b| a == b),
                (I32Ne, I32NeI, BrI32Ne, BrI32NeI, I32Eq, I32EqI, u32, |a, b| a != b),
                (I32LtS, I32LtSI, BrI32LtS, BrI32LtSI, I32GeS, I32GeSI, i32, |a, b| a < b),
                (I32LtU, I32LtUI, BrI32LtU, BrI32LtUI, I32GeU, I32GeUI, u32, |a, b| a < b),
                (I32GtS, I32GtSI, BrI32GtS, BrI32GtSI, I32LeS, I32LeSI, i32, |a, b| a > b),
                (I32GtU, I32GtUI, BrI32GtU, BrI32GtUI, I32LeU, I32LeUI, u32, |a, b| a > b),
                (I32LeS, I32LeSI, BrI32LeS, BrI32LeSI, I32GtS, I32GtSI, i32, |a, b| a <= b),
                (I32LeU, I32LeUI, BrI32LeU, BrI32LeUI, I32GtU, I32GtUI, u32, |a, b| a <= b),
                (I32GeS, I32GeSI, BrI32GeS, BrI32GeSI, I32LtS, I32LtSI, i32, |a, b| a >= b),
                (I32GeU, I32GeUI, BrI32GeU, BrI32GeUI, I32LtU, I32LtUI, u32, |a, b| a >= b),
                (I64Eq, I64EqI, BrI64Eq, BrI64EqI, I64Ne, I64NeI, u64, |a, b| a == b),
                (I64Ne, I64NeI, BrI64Ne, BrI64NeI, I64Eq, I64EqI, u64, |a, b| a != b),
                (I64LtS, I64LtSI, BrI64LtS, BrI64LtSI, I64GeS, I64GeSI, i64, |a, b| a < b),
                (I64LtU, I64LtUI, BrI64LtU, BrI64LtUI, I64GeU, I64GeUI, u64, |a, b| a < b),
                (I64GtS, I64GtSI, BrI64GtS, BrI64GtSI, I64LeS, I64LeSI, i64, |a, b| a > b),
                (I64GtU, I64GtUI, BrI64GtU, BrI64GtUI, I64LeU, I64LeUI, u64, |a, b| a > b),
                (I64LeS, I64LeSI, BrI64LeS, BrI64LeSI, I64GtS, I64GtSI, i64, |a, b| a <= b),
                (I64LeU, I64LeUI, BrI64LeU, BrI64LeUI, I64GtU, I64GtUI, u64, |a, b| a <= b),
                (I64GeS, I64GeSI, BrI64GeS, BrI64GeSI, I64LtS, I64LtSI, i64, |a, b| a >= b),
                (I64GeU, I64GeUI, BrI64GeU, BrI64GeUI, I64LtU, I64LtUI, u64, |a, b| a >= b),
            }
            fbin {
                (F32Add, f32, |a, b| a + b),
                (F32Sub, f32, |a, b| a - b),
                (F32Mul, f32, |a, b| a * b),
                (F32Div, f32, |a, b| a / b),
                (F32Min, f32, |a, b| f32::minimum_of(a, b)),
                (F32Max, f32, |a, b| f32::maximum_of(a, b)),
                (F32Copysign, f32, |a, b| a.copysign(b)),
                (F32Eq, f32, |a, b| a == b),
                (F32Ne, f32, |a, b| a != b),
                (F32Lt, f32, |a, b| a < b),
                (F32Gt, f32, |a, b| a > b),
                (F32Le, f32, |a, b| a <= b),
                (F32Ge, f32, |a, b| a >= b),
                (F64Add, f64, |a, b| a + b),
                (F64Sub, f64, |a, b| a - b),
                (F64Mul, f64, |a, b| a * b),
                (F64Div, f64, |a, b| a / b),
                (F64Min, f64, |a, b| f64::minimum_of(a, b)),
                (F64Max, f64, |a, b| f64::maximum_of(a, b)),
                (F64Copysign, f64, |a, b| a.copysign(b)),
                (F64Eq, f64, |a, b| a == b),
                (F64Ne, f64, |a, b| a != b),
                (F64Lt, f64, |a, b| a < b),
                (F64Gt, f64, |a, b| a > b),
                (F64Le, f64, |a, b| a <= b),
                (F64Ge, f64, |a, b| a >= b),
            }
            trybin {
                (I32DivS, i32, |a, b| div_s(b == 0, a.checked_div(b))),
                (I32DivU, u32, |a, b| a.checked_div(b).ok_or(Trap::DivideByZero)),
                (I32RemS, i32, |a, b| rem(b == 0, a.wrapping_rem(if b == 0 { 1 } else { b }))),
                (I32RemU, u32, |a, b| a.checked_rem(b).ok_or(Trap::DivideByZero)),
                (I64DivS, i64, |a, b| div_s(b == 0, a.checked_div(b))),
                (I64DivU, u64, |a, b| a.checked_div(b).ok_or(Trap::DivideByZero)),
                (I64RemS, i64, |a, b| rem(b == 0, a.wrapping_rem(if b == 0 { 1 } else { b }))),
                (I64RemU, u64, |a, b| a.checked_rem(b).ok_or(Trap::DivideByZero)),
            }
            un {
                (I32Clz, u32, |a| a.leading_zeros()),
                (I32Ctz, u32, |a| a.trailing_zeros()),
                (I32Popcnt, u32, |a| a.count_ones()),
                (I64Clz, u64, |a| u64::from(a.leading_zeros())),
                (I64Ctz, u64, |a| u64::from(a.trailing_zeros())),
                (I64Popcnt, u64, |a| u64::from(a.count_ones())),
                (I32Extend8S, i32, |a| i32::from(a as i8)),
                (I32Extend16S, i32, |a| i32::from(a as i16)),
                (I64Extend8S, i64, |a| i64::from(a as i8)),
                (I64Extend16S, i64, |a| i64::from(a as i16)),
                (I64Extend32S, i64, |a| i64::from(a as i32)),
                (I32WrapI64, u64, |a| a as u32),
                (I64ExtendI32S, i32, |a| i64::from(a)),
                (I64ExtendI32U, u32, |a| u64::from(a)),
                (F32Abs, f32, |a| a.abs()),
                (F32Neg, f32, |a| -a),
                (F32Ceil, f32, |a| a.ceil().quiet()),
                (F32Floor, f32, |a| a.floor().quiet()),
                (F32Trunc, f32, |a| a.trunc().quiet()),
                (F32Nearest, f32, |a| a.round_ties_even().quiet()),
                (F32Sqrt, f32, |a| a.sqrt()),
                (F32ConvertI32S, i32, |a| a as f32),
                (F32ConvertI32U, u32, |a| a as f32),
                (I32TruncSatF32S, f32, |a| a as i32),
                (I32TruncSatF32U, f32, |a| a as u32),
                (F32ConvertI64S, i64, |a| a as f32),
                (F32ConvertI64U, u64, |a| a as f32),
                (I64TruncSatF32S, f32, |a| a as i64),
                (I64TruncSatF32U, f32, |a| a as u64),
                (F64Abs, f64, |a| a.abs()),
                (F64Neg, f64, |a| -a),
                (F64Ceil, f64, |a| a.ceil().quiet()),
                (F64Floor, f64, |a| a.floor().quiet()),
                (F64Trunc, f64, |a| a.trunc().quiet()),
                (F64Nearest, f64, |a| a.round_ties_even().quiet()),
                (F64Sqrt, f64, |a| a.sqrt()),
                (F64ConvertI32S, i32, |a| a as f64),
                (F64ConvertI32U, u32, |a| a as f64),
                (I32TruncSatF64S, f64, |a| a as i32),
                (I32TruncSatF64U, f64, |a| a as u32),
                (F64ConvertI64S, i64, |a| a as f64),
                (F64ConvertI64U, u64, |a| a as f64),
                (I64TruncSatF64S, f64, |a| a as i64),
                (I64TruncSatF64U, f64, |a| a as u64),
                (F32DemoteF64, f64, |a| a as f32),
                (F64PromoteF32, f32, |a| f64::from(a)),
            }
            tryun {
                (I32TruncF32S, f32, |a| trunc(a.is_nan(), (-2_147_483_648.0..2_147_483_648.0).contains(&a), a as i32)),
                (I32TruncF64S, f64, |a| trunc(a.is_nan(), a > -2_147_483_649.0 && a < 2_147_483_648.0, a as i32)),
                (I32TruncF32U, f32, |a| trunc(a.is_nan(), a > -1.0 && a < 4_294_967_296.0, a as u32)),
                (I32TruncF64U, f64, |a| trunc(a.is_nan(), a > -1.0 && a < 4_294_967_296.0, a as u32)),
                (I64TruncF32S, f32, |a| trunc(a.is_nan(), (-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&a), a as i64)),
                (I64TruncF64S, f64, |a| trunc(a.is_nan(), (-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&a), a as i64)),
                (I64TruncF32U, f32, |a| trunc(a.is_nan(), a > -1.0 && a < 18_446_744_073_709_551_616.0, a as u64)),
                (I64TruncF64U, f64, |a| trunc(a.is_nan(), a > -1.0 && a < 18_446_744_073_709_551_616.0, a as u64)),
            }
            load {
                (I32Load, u32, |a| a),
                (I64Load, u64, |a| a),
                (F32Load, u32, |a| a),
                (F64Load, u64, |a| a),
                (I32Load8S, i8, |a| i32::from(a)),
                (I32Load8U, u8, |a| u32::from(a)),
                (I32Load16S, i16, |a| i32::from(a)),
                (I32Load16U, u16, |a| u32::from(a)),
                (I64Load8S, i8, |a| i64::from(a)),
                (I64Load8U, u8, |a| u64::from(a)),
                (I64Load16S, i16, |a| i64::from(a)),
                (I64Load16U, u16, |a| u64::from(a)),
                (I64Load32S, i32, |a| i64::from(a)),
                (I64Load32U, u32, |a| u64::from(a)),
            }
            store {
                (I32Store, u32),
                (I64Store, u64),
                (F32Store, u32),
                (F64Store, u64),
                (I32Store8, u8),
                (I32Store16, u16),
                (I64Store8, u8),
                (I64Store16, u16),
                (I64Store32, u32),
            }
        }
    };
}
pub(crate) use operations;

macro_rules! define {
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
        /// An operation. `d` is the register written, `to` an index into the function's code.
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub(crate) enum Op {
            Unreachable,
            Br { to: u32 },
            BrIf { c: Reg, to: u32 },
            BrIfZero { c: Reg, to: u32 },
            /// Goes to one of the `n + 1` branches that follow, the last if `i` is `n` or more.
            BrTable { i: Reg, n: u32 },
            /// Returns nothing, or what is in place already.
            Return,
            ReturnOne { a: Reg },
            ReturnMany { from: Reg, n: Reg },
            /// The arguments are in the registers from `at`, and so are the results after it.
            Call { at: Reg, f: u32 },
            CallIndirect { i: Reg, at: Reg, table: Reg, ty: u32 },
            /// A call that this function's frame is given to. For a function of the host it is an
            /// ordinary one, and what follows returns.
            TailCall { at: Reg, f: u32 },
            TailCallIndirect { i: Reg, at: Reg, table: Reg, ty: u32 },
            /// Calls the function register `i` refers to.
            CallRef { i: Reg, at: Reg },
            TailCallRef { i: Reg, at: Reg },
            /// Throws an exception of the tag, with the values from `at` on.
            Throw { at: Reg, tag: u32 },
            ThrowRef { a: Reg },
            /// Traps if the reference is null.
            NonNull { a: Reg },
            /// Whether a reference is of the type at `i` in [`Code::casts`].
            Is { d: Reg, a: Reg, i: u32 },
            /// The operation at `i` in [`Code::heap`], on the registers from `at` on.
            Heap { at: Reg, i: u32 },
            /// The access after it is to another memory than the first, or by a 64-bit address:
            /// [`Code::far`] has the memory and the offset.
            Far { i: u32 },
            Copy { d: Reg, a: Reg },
            /// A 64-bit constant that is `v`, sign-extended.
            Const { d: Reg, v: i32 },
            /// A 64-bit constant from the function's list.
            ConstWide { d: Reg, i: u32 },
            Select { d: Reg, a: Reg, b: Reg, c: Reg },
            GlobalGet { d: Reg, g: u32 },
            GlobalSet { a: Reg, g: u32 },
            RefFunc { d: Reg, f: u32 },
            MemorySize { d: Reg, m: Reg },
            MemoryGrow { d: Reg, a: Reg, m: Reg },
            MemoryFill { d: Reg, v: Reg, n: Reg, m: Reg },
            MemoryCopy { d: Reg, s: Reg, n: Reg, to: Reg, from: Reg },
            MemoryInit { at: Reg, m: Reg, data: u32 },
            DataDrop { data: u32 },
            TableGet { d: Reg, i: Reg, table: u32 },
            TableSet { i: Reg, v: Reg, table: u32 },
            TableSize { d: Reg, table: u32 },
            TableGrow { d: Reg, v: Reg, n: Reg, table: u32 },
            TableFill { i: Reg, v: Reg, n: Reg, table: u32 },
            TableCopy { at: Reg, dst: Reg, src: Reg },
            TableInit { at: Reg, table: Reg, elem: u32 },
            ElemDrop { elem: u32 },
            // A vector is in two registers, of which these name the first.
            CopyVector { d: Reg, a: Reg },
            SelectVector { d: Reg, a: Reg, b: Reg, c: Reg },
            GetVector { d: Reg, g: u32 },
            SetVector { a: Reg, g: u32 },
            Vector1 { d: Reg, a: Reg, op: Un },
            Vector2 { d: Reg, a: Reg, b: Reg, op: Bin },
            Vector3 { d: Reg, a: Reg, b: Reg, c: Reg, op: Ter },
            /// The numbers of the lanes are in the function's list, from `i`.
            Shuffle { d: Reg, a: Reg, b: Reg, i: u32 },
            /// The result is an `i32`.
            Test { d: Reg, a: Reg, op: Un },
            Extract { d: Reg, a: Reg, lane: u8, op: Lane },
            Replace { d: Reg, a: Reg, v: Reg, lane: u8, op: Lane },
            LoadVector { d: Reg, a: Reg, off: u32 },
            StoreVector { a: Reg, v: Reg, off: u32 },
            LoadLanes { d: Reg, a: Reg, off: u32, op: Load },
            /// The address is in register `at`, and the vector after it.
            LoadLane { d: Reg, at: Reg, off: u32, part: Part },
            StoreLane { a: Reg, v: Reg, off: u32, part: Part },
            $($bin { d: Reg, a: Reg, b: Reg }, $bin_i { d: Reg, a: Reg, b: i32 },)*
            $(
                $cmp { d: Reg, a: Reg, b: Reg }, $cmp_i { d: Reg, a: Reg, b: i32 },
                $br { a: Reg, b: Reg, to: u32 }, $br_i { a: Reg, b: i32, to: u32 },
            )*
            $($fbin { d: Reg, a: Reg, b: Reg },)*
            $($tbin { d: Reg, a: Reg, b: Reg },)*
            $($un { d: Reg, a: Reg },)*
            $($tun { d: Reg, a: Reg },)*
            $($load { d: Reg, a: Reg, off: u32 },)*
            $($store { a: Reg, v: Reg, off: u32 },)*
        }

        impl Op {
            /// The register a value was calculated into, to calculate it into another.
            pub(crate) fn result(&mut self) -> Option<&mut Reg> {
                match self {
                    Self::Copy { d, .. }
                    | Self::Const { d, .. }
                    | Self::ConstWide { d, .. }
                    | Self::Select { d, .. }
                    | Self::GlobalGet { d, .. }
                    | Self::RefFunc { d, .. }
                    | Self::MemorySize { d, .. }
                    | Self::CopyVector { d, .. }
                    | Self::SelectVector { d, .. }
                    | Self::GetVector { d, .. }
                    | Self::Vector1 { d, .. }
                    | Self::Vector2 { d, .. }
                    | Self::Vector3 { d, .. }
                    | Self::Shuffle { d, .. }
                    | Self::Test { d, .. }
                    | Self::Extract { d, .. }
                    | Self::Replace { d, .. }
                    | Self::LoadVector { d, .. }
                    | Self::LoadLanes { d, .. }
                    | Self::LoadLane { d, .. }
                    | Self::MemoryGrow { d, .. }
                    | Self::TableGet { d, .. }
                    | Self::TableSize { d, .. }
                    | Self::TableGrow { d, .. } => Some(d),
                    $(Self::$bin { d, .. } | Self::$bin_i { d, .. } => Some(d),)*
                    $(Self::$cmp { d, .. } | Self::$cmp_i { d, .. } => Some(d),)*
                    $(Self::$fbin { d, .. } => Some(d),)*
                    $(Self::$tbin { d, .. } => Some(d),)*
                    $(Self::$un { d, .. } => Some(d),)*
                    $(Self::$tun { d, .. } => Some(d),)*
                    $(Self::$load { d, .. } => Some(d),)*
                    _ => None,
                }
            }

            /// Where a branch goes.
            pub(crate) fn target(&mut self) -> Option<&mut u32> {
                match self {
                    Self::Br { to } | Self::BrIf { to, .. } | Self::BrIfZero { to, .. } => Some(to),
                    $(Self::$br { to, .. } | Self::$br_i { to, .. } => Some(to),)*
                    _ => None,
                }
            }

            /// The opposite of an integer comparison.
            pub(crate) fn negated(self) -> Option<Self> {
                Some(match self {
                    $(
                        Self::$cmp { d, a, b } => Self::$not { d, a, b },
                        Self::$cmp_i { d, a, b } => Self::$not_i { d, a, b },
                    )*
                    _ => return None,
                })
            }

            /// An integer comparison as a branch taken when it holds.
            pub(crate) fn branch(self) -> Option<Self> {
                let to = 0;
                Some(match self {
                    $(
                        Self::$cmp { a, b, .. } => Self::$br { a, b, to },
                        Self::$cmp_i { a, b, .. } => Self::$br_i { a, b, to },
                    )*
                    _ => return None,
                })
            }
        }
    };
}
operations!(define);

/// Operations are read one after the other, so they are kept small.
const _: () = assert!(size_of::<Op>() == 12);

/// Where an access that has an [`Op::Far`] before it goes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Far {
    pub memory: u32,
    pub offset: u64,
    /// Whether the address is an `i64`.
    pub wide: bool,
}

/// Where exceptions from some operations of a function go.
#[derive(Clone, Debug)]
pub(crate) struct Handler {
    /// The operations, the last one not included.
    pub from: u32,
    pub to: u32,
    /// How many blocks are around those operations.
    pub level: u32,
    pub catches: Vec<Catch>,
    /// Only handlers of at most this level come next, when no clause catches.
    pub delegate: Option<u32>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Catch {
    /// The tag among those of the module, or any.
    pub tag: Option<u32>,
    /// The first register for the exception's values, and that for the exception itself.
    pub at: Option<Reg>,
    pub exception: Option<Reg>,
    pub pc: u32,
}

/// A translated function.
#[derive(Debug, Default)]
pub(crate) struct Code {
    pub ops: Box<[Op]>,
    pub wide: Box<[u64]>,
    pub far: Box<[Far]>,
    pub casts: Box<[RefType]>,
    pub heap: Box<[HeapOp]>,
    /// Inner ones before those around them.
    pub handlers: Box<[Handler]>,
    /// The registers from `params` to `locals` are zero at the start.
    pub params: u32,
    pub locals: u32,
    /// All registers. What a function calls starts at one of them.
    pub registers: u32,
}
