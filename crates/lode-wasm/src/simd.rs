//! Vectors: 128 bits in two registers, the low half first.
//!
//! The operations are functions out of the interpreter's loop, as arrays of lanes, which the
//! compiler makes vector instructions of.
use std::array::from_fn;

use crate::{
    Trap,
    code::{Float, Slot},
};

/// A vector as lanes.
pub(crate) trait Vector: Copy {
    fn of(bits: u128) -> Self;
    fn bits(self) -> u128;
}

impl Vector for u128 {
    fn of(bits: u128) -> Self {
        bits
    }
    fn bits(self) -> u128 {
        self
    }
}

macro_rules! lanes {
    ($(($ty:ty, $n:literal, $size:literal),)*) => {
        $(impl Vector for [$ty; $n] {
            #[inline(always)]
            fn of(bits: u128) -> Self {
                let bytes = bits.to_le_bytes();
                from_fn(|i| <$ty>::from_le_bytes(from_fn(|j| bytes[i * $size + j])))
            }
            #[inline(always)]
            fn bits(self) -> u128 {
                let mut bytes = [0; 16];
                for (to, lane) in bytes.chunks_exact_mut($size).zip(self) {
                    to.copy_from_slice(&lane.to_le_bytes());
                }
                u128::from_le_bytes(bytes)
            }
        })*
    };
}
lanes! {
    (i8, 16, 1),
    (u8, 16, 1),
    (i16, 8, 2),
    (u16, 8, 2),
    (i32, 4, 4),
    (u32, 4, 4),
    (f32, 4, 4),
    (i64, 2, 8),
    (u64, 2, 8),
    (f64, 2, 8),
}

/// What is in the memory for a load: some lanes, or one.
pub(crate) trait Bytes: Sized {
    const SIZE: usize;
    fn read(bytes: &[u8]) -> Self;
}

macro_rules! bytes {
    ($($ty:ty)*) => {
        $(impl<const N: usize> Bytes for [$ty; N] {
            const SIZE: usize = N * size_of::<$ty>();
            #[inline(always)]
            fn read(bytes: &[u8]) -> Self {
                from_fn(|i| <$ty>::from_le_bytes(from_fn(|j| bytes[i * size_of::<$ty>() + j])))
            }
        })*
    };
}
bytes!(i8 u8 i16 u16 i32 u32 u64);

#[inline(always)]
fn zip<T: Copy, U, const N: usize>(a: [T; N], b: [T; N], f: impl Fn(T, T) -> U) -> [U; N] {
    from_fn(|i| f(a[i], b[i]))
}

/// A bit for each lane.
#[inline(always)]
fn signs<const N: usize>(negative: [bool; N]) -> u32 {
    (0..N).fold(0, |bits, i| bits | u32::from(negative[i]) << i)
}

/// The rounded product of two fractions of 15 bits.
#[inline(always)]
fn q15(a: i16, b: i16) -> i16 {
    let product = (i32::from(a) * i32::from(b) + 0x4000) >> 15;
    product.min(i32::from(i16::MAX)) as i16
}

/// The sums of pairs of products.
#[inline(always)]
fn dot(a: [i8; 16], b: [i8; 16]) -> [i16; 8] {
    let product = |i: usize| i16::from(a[i]) * i16::from(b[i]);
    from_fn(|i| product(2 * i).wrapping_add(product(2 * i + 1)))
}

/// Lane `i & 15` of the first operand, or of the second from 16 on.
pub(crate) fn shuffle(a: u128, b: u128, lanes: u128) -> u128 {
    let (a, b, lanes): ([u8; 16], [u8; 16], [u8; 16]) =
        (Vector::of(a), Vector::of(b), Vector::of(lanes));
    lanes
        .map(|i| {
            if i < 16 {
                a[usize::from(i)]
            } else {
                b[usize::from(i & 15)]
            }
        })
        .bits()
}

/// The vector operations by the kinds of their operands:
/// - `un`, `bin`, `ter`: one, two or three vectors, and a vector as the result;
/// - `shift`: a vector and an `i32`, which counts modulo the size of a lane;
/// - `test`: a vector, and an `i32` as the result;
/// - `extract`, `replace`: also the number of a lane; what is taken out, or put in;
/// - `splat`: a number, and a vector as the result;
/// - `load`: what is in the memory, and the vector made of it.
macro_rules! vectors {
    ($use:ident) => {
        $use! {
            un {
                (I8x16Abs, [i8; 16], |a| a.map(i8::wrapping_abs)),
                (I8x16Neg, [i8; 16], |a| a.map(i8::wrapping_neg)),
                (I16x8Abs, [i16; 8], |a| a.map(i16::wrapping_abs)),
                (I16x8Neg, [i16; 8], |a| a.map(i16::wrapping_neg)),
                (I32x4Abs, [i32; 4], |a| a.map(i32::wrapping_abs)),
                (I32x4Neg, [i32; 4], |a| a.map(i32::wrapping_neg)),
                (I64x2Abs, [i64; 2], |a| a.map(i64::wrapping_abs)),
                (I64x2Neg, [i64; 2], |a| a.map(i64::wrapping_neg)),
                (F32x4Ceil, [f32; 4], |a| a.map(|a| a.ceil().quiet())),
                (F32x4Floor, [f32; 4], |a| a.map(|a| a.floor().quiet())),
                (F32x4Trunc, [f32; 4], |a| a.map(|a| a.trunc().quiet())),
                (F32x4Nearest, [f32; 4], |a| a.map(|a| a.round_ties_even().quiet())),
                (F32x4Abs, [f32; 4], |a| a.map(|a| a.abs())),
                (F32x4Sqrt, [f32; 4], |a| a.map(|a| a.sqrt())),
                (F32x4Neg, [f32; 4], |a| a.map(|a| -a)),
                (F64x2Ceil, [f64; 2], |a| a.map(|a| a.ceil().quiet())),
                (F64x2Floor, [f64; 2], |a| a.map(|a| a.floor().quiet())),
                (F64x2Trunc, [f64; 2], |a| a.map(|a| a.trunc().quiet())),
                (F64x2Nearest, [f64; 2], |a| a.map(|a| a.round_ties_even().quiet())),
                (F64x2Abs, [f64; 2], |a| a.map(|a| a.abs())),
                (F64x2Sqrt, [f64; 2], |a| a.map(|a| a.sqrt())),
                (F64x2Neg, [f64; 2], |a| a.map(|a| -a)),
                (I16x8ExtendLowI8x16S, [i8; 16], |a| {
                    let out: [i16; 8] = from_fn(|i| i16::from(a[i]));
                    out
                }),
                (I16x8ExtendHighI8x16S, [i8; 16], |a| {
                    let out: [i16; 8] = from_fn(|i| i16::from(a[i + 8]));
                    out
                }),
                (I16x8ExtAddPairwiseI8x16S, [i8; 16], |a| {
                    let out: [i16; 8] = from_fn(|i| i16::from(a[2 * i]) + i16::from(a[2 * i + 1]));
                    out
                }),
                (I16x8ExtendLowI8x16U, [u8; 16], |a| {
                    let out: [u16; 8] = from_fn(|i| u16::from(a[i]));
                    out
                }),
                (I16x8ExtendHighI8x16U, [u8; 16], |a| {
                    let out: [u16; 8] = from_fn(|i| u16::from(a[i + 8]));
                    out
                }),
                (I16x8ExtAddPairwiseI8x16U, [u8; 16], |a| {
                    let out: [u16; 8] = from_fn(|i| u16::from(a[2 * i]) + u16::from(a[2 * i + 1]));
                    out
                }),
                (I32x4ExtendLowI16x8S, [i16; 8], |a| {
                    let out: [i32; 4] = from_fn(|i| i32::from(a[i]));
                    out
                }),
                (I32x4ExtendHighI16x8S, [i16; 8], |a| {
                    let out: [i32; 4] = from_fn(|i| i32::from(a[i + 4]));
                    out
                }),
                (I32x4ExtAddPairwiseI16x8S, [i16; 8], |a| {
                    let out: [i32; 4] = from_fn(|i| i32::from(a[2 * i]) + i32::from(a[2 * i + 1]));
                    out
                }),
                (I32x4ExtendLowI16x8U, [u16; 8], |a| {
                    let out: [u32; 4] = from_fn(|i| u32::from(a[i]));
                    out
                }),
                (I32x4ExtendHighI16x8U, [u16; 8], |a| {
                    let out: [u32; 4] = from_fn(|i| u32::from(a[i + 4]));
                    out
                }),
                (I32x4ExtAddPairwiseI16x8U, [u16; 8], |a| {
                    let out: [u32; 4] = from_fn(|i| u32::from(a[2 * i]) + u32::from(a[2 * i + 1]));
                    out
                }),
                (I64x2ExtendLowI32x4S, [i32; 4], |a| {
                    let out: [i64; 2] = from_fn(|i| i64::from(a[i]));
                    out
                }),
                (I64x2ExtendHighI32x4S, [i32; 4], |a| {
                    let out: [i64; 2] = from_fn(|i| i64::from(a[i + 2]));
                    out
                }),
                (I64x2ExtendLowI32x4U, [u32; 4], |a| {
                    let out: [u64; 2] = from_fn(|i| u64::from(a[i]));
                    out
                }),
                (I64x2ExtendHighI32x4U, [u32; 4], |a| {
                    let out: [u64; 2] = from_fn(|i| u64::from(a[i + 2]));
                    out
                }),
                (V128Not, u128, |a| !a),
                (I8x16Popcnt, [u8; 16], |a| a.map(|a| a.count_ones() as u8)),
                (I32x4TruncSatF32x4S, [f32; 4], |a| a.map(|a| a as i32)),
                (I32x4TruncSatF32x4U, [f32; 4], |a| a.map(|a| a as u32)),
                (I32x4TruncSatF64x2SZero, [f64; 2], |a| [a[0] as i32, a[1] as i32, 0, 0]),
                (I32x4TruncSatF64x2UZero, [f64; 2], |a| [a[0] as u32, a[1] as u32, 0, 0]),
                (I32x4RelaxedTruncF32x4S, [f32; 4], |a| a.map(|a| a as i32)),
                (I32x4RelaxedTruncF32x4U, [f32; 4], |a| a.map(|a| a as u32)),
                (I32x4RelaxedTruncF64x2SZero, [f64; 2], |a| [a[0] as i32, a[1] as i32, 0, 0]),
                (I32x4RelaxedTruncF64x2UZero, [f64; 2], |a| [a[0] as u32, a[1] as u32, 0, 0]),
                (F32x4ConvertI32x4S, [i32; 4], |a| a.map(|a| a as f32)),
                (F32x4ConvertI32x4U, [u32; 4], |a| a.map(|a| a as f32)),
                (F64x2ConvertLowI32x4S, [i32; 4], |a| [f64::from(a[0]), f64::from(a[1])]),
                (F64x2ConvertLowI32x4U, [u32; 4], |a| [f64::from(a[0]), f64::from(a[1])]),
                (F32x4DemoteF64x2Zero, [f64; 2], |a| [a[0] as f32, a[1] as f32, 0.0, 0.0]),
                (F64x2PromoteLowF32x4, [f32; 4], |a| [f64::from(a[0]), f64::from(a[1])]),
            }
            bin {
                (I8x16Eq, [i8; 16], |a, b| zip(a, b, |a, b| -i8::from(a == b))),
                (I8x16Ne, [i8; 16], |a, b| zip(a, b, |a, b| -i8::from(a != b))),
                (I8x16LtS, [i8; 16], |a, b| zip(a, b, |a, b| -i8::from(a < b))),
                (I8x16LtU, [u8; 16], |a, b| zip(a, b, |a, b| -i8::from(a < b))),
                (I8x16GtS, [i8; 16], |a, b| zip(a, b, |a, b| -i8::from(a > b))),
                (I8x16GtU, [u8; 16], |a, b| zip(a, b, |a, b| -i8::from(a > b))),
                (I8x16LeS, [i8; 16], |a, b| zip(a, b, |a, b| -i8::from(a <= b))),
                (I8x16LeU, [u8; 16], |a, b| zip(a, b, |a, b| -i8::from(a <= b))),
                (I8x16GeS, [i8; 16], |a, b| zip(a, b, |a, b| -i8::from(a >= b))),
                (I8x16GeU, [u8; 16], |a, b| zip(a, b, |a, b| -i8::from(a >= b))),
                (I8x16Add, [i8; 16], |a, b| zip(a, b, i8::wrapping_add)),
                (I8x16Sub, [i8; 16], |a, b| zip(a, b, i8::wrapping_sub)),
                (I8x16AddSatS, [i8; 16], |a, b| zip(a, b, i8::saturating_add)),
                (I8x16SubSatS, [i8; 16], |a, b| zip(a, b, i8::saturating_sub)),
                (I8x16AddSatU, [u8; 16], |a, b| zip(a, b, u8::saturating_add)),
                (I8x16SubSatU, [u8; 16], |a, b| zip(a, b, u8::saturating_sub)),
                (I8x16AvgrU, [u8; 16], |a, b| zip(a, b, |a, b| (u16::from(a) + u16::from(b)).div_ceil(2) as u8)),
                (I8x16MinS, [i8; 16], |a, b| zip(a, b, |a, b| a.min(b))),
                (I8x16MaxS, [i8; 16], |a, b| zip(a, b, |a, b| a.max(b))),
                (I8x16MinU, [u8; 16], |a, b| zip(a, b, |a, b| a.min(b))),
                (I8x16MaxU, [u8; 16], |a, b| zip(a, b, |a, b| a.max(b))),
                (I16x8Eq, [i16; 8], |a, b| zip(a, b, |a, b| -i16::from(a == b))),
                (I16x8Ne, [i16; 8], |a, b| zip(a, b, |a, b| -i16::from(a != b))),
                (I16x8LtS, [i16; 8], |a, b| zip(a, b, |a, b| -i16::from(a < b))),
                (I16x8LtU, [u16; 8], |a, b| zip(a, b, |a, b| -i16::from(a < b))),
                (I16x8GtS, [i16; 8], |a, b| zip(a, b, |a, b| -i16::from(a > b))),
                (I16x8GtU, [u16; 8], |a, b| zip(a, b, |a, b| -i16::from(a > b))),
                (I16x8LeS, [i16; 8], |a, b| zip(a, b, |a, b| -i16::from(a <= b))),
                (I16x8LeU, [u16; 8], |a, b| zip(a, b, |a, b| -i16::from(a <= b))),
                (I16x8GeS, [i16; 8], |a, b| zip(a, b, |a, b| -i16::from(a >= b))),
                (I16x8GeU, [u16; 8], |a, b| zip(a, b, |a, b| -i16::from(a >= b))),
                (I16x8Add, [i16; 8], |a, b| zip(a, b, i16::wrapping_add)),
                (I16x8Sub, [i16; 8], |a, b| zip(a, b, i16::wrapping_sub)),
                (I16x8Mul, [i16; 8], |a, b| zip(a, b, i16::wrapping_mul)),
                (I16x8AddSatS, [i16; 8], |a, b| zip(a, b, i16::saturating_add)),
                (I16x8SubSatS, [i16; 8], |a, b| zip(a, b, i16::saturating_sub)),
                (I16x8AddSatU, [u16; 8], |a, b| zip(a, b, u16::saturating_add)),
                (I16x8SubSatU, [u16; 8], |a, b| zip(a, b, u16::saturating_sub)),
                (I16x8AvgrU, [u16; 8], |a, b| zip(a, b, |a, b| (u32::from(a) + u32::from(b)).div_ceil(2) as u16)),
                (I16x8MinS, [i16; 8], |a, b| zip(a, b, |a, b| a.min(b))),
                (I16x8MaxS, [i16; 8], |a, b| zip(a, b, |a, b| a.max(b))),
                (I16x8MinU, [u16; 8], |a, b| zip(a, b, |a, b| a.min(b))),
                (I16x8MaxU, [u16; 8], |a, b| zip(a, b, |a, b| a.max(b))),
                (I32x4Eq, [i32; 4], |a, b| zip(a, b, |a, b| -i32::from(a == b))),
                (I32x4Ne, [i32; 4], |a, b| zip(a, b, |a, b| -i32::from(a != b))),
                (I32x4LtS, [i32; 4], |a, b| zip(a, b, |a, b| -i32::from(a < b))),
                (I32x4LtU, [u32; 4], |a, b| zip(a, b, |a, b| -i32::from(a < b))),
                (I32x4GtS, [i32; 4], |a, b| zip(a, b, |a, b| -i32::from(a > b))),
                (I32x4GtU, [u32; 4], |a, b| zip(a, b, |a, b| -i32::from(a > b))),
                (I32x4LeS, [i32; 4], |a, b| zip(a, b, |a, b| -i32::from(a <= b))),
                (I32x4LeU, [u32; 4], |a, b| zip(a, b, |a, b| -i32::from(a <= b))),
                (I32x4GeS, [i32; 4], |a, b| zip(a, b, |a, b| -i32::from(a >= b))),
                (I32x4GeU, [u32; 4], |a, b| zip(a, b, |a, b| -i32::from(a >= b))),
                (I32x4Add, [i32; 4], |a, b| zip(a, b, i32::wrapping_add)),
                (I32x4Sub, [i32; 4], |a, b| zip(a, b, i32::wrapping_sub)),
                (I32x4Mul, [i32; 4], |a, b| zip(a, b, i32::wrapping_mul)),
                (I32x4MinS, [i32; 4], |a, b| zip(a, b, |a, b| a.min(b))),
                (I32x4MaxS, [i32; 4], |a, b| zip(a, b, |a, b| a.max(b))),
                (I32x4MinU, [u32; 4], |a, b| zip(a, b, |a, b| a.min(b))),
                (I32x4MaxU, [u32; 4], |a, b| zip(a, b, |a, b| a.max(b))),
                (I64x2Eq, [i64; 2], |a, b| zip(a, b, |a, b| -i64::from(a == b))),
                (I64x2Ne, [i64; 2], |a, b| zip(a, b, |a, b| -i64::from(a != b))),
                (I64x2LtS, [i64; 2], |a, b| zip(a, b, |a, b| -i64::from(a < b))),
                (I64x2GtS, [i64; 2], |a, b| zip(a, b, |a, b| -i64::from(a > b))),
                (I64x2LeS, [i64; 2], |a, b| zip(a, b, |a, b| -i64::from(a <= b))),
                (I64x2GeS, [i64; 2], |a, b| zip(a, b, |a, b| -i64::from(a >= b))),
                (I64x2Add, [i64; 2], |a, b| zip(a, b, i64::wrapping_add)),
                (I64x2Sub, [i64; 2], |a, b| zip(a, b, i64::wrapping_sub)),
                (I64x2Mul, [i64; 2], |a, b| zip(a, b, i64::wrapping_mul)),
                (F32x4Eq, [f32; 4], |a, b| zip(a, b, |a, b| -i32::from(a == b))),
                (F32x4Ne, [f32; 4], |a, b| zip(a, b, |a, b| -i32::from(a != b))),
                (F32x4Lt, [f32; 4], |a, b| zip(a, b, |a, b| -i32::from(a < b))),
                (F32x4Gt, [f32; 4], |a, b| zip(a, b, |a, b| -i32::from(a > b))),
                (F32x4Le, [f32; 4], |a, b| zip(a, b, |a, b| -i32::from(a <= b))),
                (F32x4Ge, [f32; 4], |a, b| zip(a, b, |a, b| -i32::from(a >= b))),
                (F32x4Add, [f32; 4], |a, b| zip(a, b, |a, b| a + b)),
                (F32x4Sub, [f32; 4], |a, b| zip(a, b, |a, b| a - b)),
                (F32x4Mul, [f32; 4], |a, b| zip(a, b, |a, b| a * b)),
                (F32x4Div, [f32; 4], |a, b| zip(a, b, |a, b| a / b)),
                (F32x4Min, [f32; 4], |a, b| zip(a, b, f32::minimum_of)),
                (F32x4Max, [f32; 4], |a, b| zip(a, b, f32::maximum_of)),
                (F32x4RelaxedMin, [f32; 4], |a, b| zip(a, b, f32::minimum_of)),
                (F32x4RelaxedMax, [f32; 4], |a, b| zip(a, b, f32::maximum_of)),
                (F32x4PMin, [f32; 4], |a, b| zip(a, b, |a, b| if b < a { b } else { a })),
                (F32x4PMax, [f32; 4], |a, b| zip(a, b, |a, b| if a < b { b } else { a })),
                (F64x2Eq, [f64; 2], |a, b| zip(a, b, |a, b| -i64::from(a == b))),
                (F64x2Ne, [f64; 2], |a, b| zip(a, b, |a, b| -i64::from(a != b))),
                (F64x2Lt, [f64; 2], |a, b| zip(a, b, |a, b| -i64::from(a < b))),
                (F64x2Gt, [f64; 2], |a, b| zip(a, b, |a, b| -i64::from(a > b))),
                (F64x2Le, [f64; 2], |a, b| zip(a, b, |a, b| -i64::from(a <= b))),
                (F64x2Ge, [f64; 2], |a, b| zip(a, b, |a, b| -i64::from(a >= b))),
                (F64x2Add, [f64; 2], |a, b| zip(a, b, |a, b| a + b)),
                (F64x2Sub, [f64; 2], |a, b| zip(a, b, |a, b| a - b)),
                (F64x2Mul, [f64; 2], |a, b| zip(a, b, |a, b| a * b)),
                (F64x2Div, [f64; 2], |a, b| zip(a, b, |a, b| a / b)),
                (F64x2Min, [f64; 2], |a, b| zip(a, b, f64::minimum_of)),
                (F64x2Max, [f64; 2], |a, b| zip(a, b, f64::maximum_of)),
                (F64x2RelaxedMin, [f64; 2], |a, b| zip(a, b, f64::minimum_of)),
                (F64x2RelaxedMax, [f64; 2], |a, b| zip(a, b, f64::maximum_of)),
                (F64x2PMin, [f64; 2], |a, b| zip(a, b, |a, b| if b < a { b } else { a })),
                (F64x2PMax, [f64; 2], |a, b| zip(a, b, |a, b| if a < b { b } else { a })),
                (I16x8ExtMulLowI8x16S, [i8; 16], |a, b| {
                    let out: [i16; 8] = from_fn(|i| i16::from(a[i]) * i16::from(b[i]));
                    out
                }),
                (I16x8ExtMulHighI8x16S, [i8; 16], |a, b| {
                    let out: [i16; 8] = from_fn(|i| i16::from(a[i + 8]) * i16::from(b[i + 8]));
                    out
                }),
                (I16x8ExtMulLowI8x16U, [u8; 16], |a, b| {
                    let out: [u16; 8] = from_fn(|i| u16::from(a[i]) * u16::from(b[i]));
                    out
                }),
                (I16x8ExtMulHighI8x16U, [u8; 16], |a, b| {
                    let out: [u16; 8] = from_fn(|i| u16::from(a[i + 8]) * u16::from(b[i + 8]));
                    out
                }),
                (I32x4ExtMulLowI16x8S, [i16; 8], |a, b| {
                    let out: [i32; 4] = from_fn(|i| i32::from(a[i]) * i32::from(b[i]));
                    out
                }),
                (I32x4ExtMulHighI16x8S, [i16; 8], |a, b| {
                    let out: [i32; 4] = from_fn(|i| i32::from(a[i + 4]) * i32::from(b[i + 4]));
                    out
                }),
                (I32x4ExtMulLowI16x8U, [u16; 8], |a, b| {
                    let out: [u32; 4] = from_fn(|i| u32::from(a[i]) * u32::from(b[i]));
                    out
                }),
                (I32x4ExtMulHighI16x8U, [u16; 8], |a, b| {
                    let out: [u32; 4] = from_fn(|i| u32::from(a[i + 4]) * u32::from(b[i + 4]));
                    out
                }),
                (I64x2ExtMulLowI32x4S, [i32; 4], |a, b| {
                    let out: [i64; 2] = from_fn(|i| i64::from(a[i]) * i64::from(b[i]));
                    out
                }),
                (I64x2ExtMulHighI32x4S, [i32; 4], |a, b| {
                    let out: [i64; 2] = from_fn(|i| i64::from(a[i + 2]) * i64::from(b[i + 2]));
                    out
                }),
                (I64x2ExtMulLowI32x4U, [u32; 4], |a, b| {
                    let out: [u64; 2] = from_fn(|i| u64::from(a[i]) * u64::from(b[i]));
                    out
                }),
                (I64x2ExtMulHighI32x4U, [u32; 4], |a, b| {
                    let out: [u64; 2] = from_fn(|i| u64::from(a[i + 2]) * u64::from(b[i + 2]));
                    out
                }),
                (I8x16NarrowI16x8S, [i16; 8], |a, b| {
                    let narrow = |v: i16| v.clamp(i8::MIN.into(), i8::MAX.into()) as i8;
                    let out: [i8; 16] =
                        from_fn(|i| narrow(if i < 8 { a[i] } else { b[i - 8] }));
                    out
                }),
                (I8x16NarrowI16x8U, [i16; 8], |a, b| {
                    let narrow = |v: i16| v.clamp(u8::MIN.into(), u8::MAX.into()) as u8;
                    let out: [u8; 16] =
                        from_fn(|i| narrow(if i < 8 { a[i] } else { b[i - 8] }));
                    out
                }),
                (I16x8NarrowI32x4S, [i32; 4], |a, b| {
                    let narrow = |v: i32| v.clamp(i16::MIN.into(), i16::MAX.into()) as i16;
                    let out: [i16; 8] =
                        from_fn(|i| narrow(if i < 4 { a[i] } else { b[i - 4] }));
                    out
                }),
                (I16x8NarrowI32x4U, [i32; 4], |a, b| {
                    let narrow = |v: i32| v.clamp(u16::MIN.into(), u16::MAX.into()) as u16;
                    let out: [u16; 8] =
                        from_fn(|i| narrow(if i < 4 { a[i] } else { b[i - 4] }));
                    out
                }),
                (V128And, u128, |a, b| a & b),
                (V128AndNot, u128, |a, b| a & !b),
                (V128Or, u128, |a, b| a | b),
                (V128Xor, u128, |a, b| a ^ b),
                (I8x16Swizzle, [u8; 16], |a, b| b.map(|i| a.get(usize::from(i)).copied().unwrap_or(0))),
                (I8x16RelaxedSwizzle, [u8; 16], |a, b| b.map(|i| a.get(usize::from(i)).copied().unwrap_or(0))),
                (I16x8Q15MulrSatS, [i16; 8], |a, b| zip(a, b, q15)),
                (I16x8RelaxedQ15mulrS, [i16; 8], |a, b| zip(a, b, q15)),
                (I32x4DotI16x8S, [i16; 8], |a, b| {
                    let product = |i: usize| i32::from(a[i]) * i32::from(b[i]);
                    let out: [i32; 4] =
                        from_fn(|i| product(2 * i).wrapping_add(product(2 * i + 1)));
                    out
                }),
                (I16x8RelaxedDotI8x16I7x16S, [i8; 16], |a, b| dot(a, b)),
            }
            ter {
                (V128Bitselect, u128, |a, b, c| (a & c) | (b & !c)),
                (I8x16RelaxedLaneselect, u128, |a, b, c| (a & c) | (b & !c)),
                (I16x8RelaxedLaneselect, u128, |a, b, c| (a & c) | (b & !c)),
                (I32x4RelaxedLaneselect, u128, |a, b, c| (a & c) | (b & !c)),
                (I64x2RelaxedLaneselect, u128, |a, b, c| (a & c) | (b & !c)),
                (F32x4RelaxedMadd, [f32; 4], |a, b, c| zip(zip(a, b, |a, b| a * b), c, |a, b| a + b)),
                (F32x4RelaxedNmadd, [f32; 4], |a, b, c| zip(zip(a, b, |a, b| -(a * b)), c, |a, b| a + b)),
                (F64x2RelaxedMadd, [f64; 2], |a, b, c| zip(zip(a, b, |a, b| a * b), c, |a, b| a + b)),
                (F64x2RelaxedNmadd, [f64; 2], |a, b, c| zip(zip(a, b, |a, b| -(a * b)), c, |a, b| a + b)),
                (I32x4RelaxedDotI8x16I7x16AddS, u128, |a, b, c| {
                    let pairs = dot(Vector::of(a), Vector::of(b));
                    let sums: [i32; 4] =
                        from_fn(|i| i32::from(pairs[2 * i]) + i32::from(pairs[2 * i + 1]));
                    zip(sums, Vector::of(c), i32::wrapping_add)
                }),
            }
            shift {
                (I8x16Shl, [i8; 16], |a, n| a.map(|a| a.wrapping_shl(n))),
                (I8x16ShrS, [i8; 16], |a, n| a.map(|a| a.wrapping_shr(n))),
                (I8x16ShrU, [u8; 16], |a, n| a.map(|a| a.wrapping_shr(n))),
                (I16x8Shl, [i16; 8], |a, n| a.map(|a| a.wrapping_shl(n))),
                (I16x8ShrS, [i16; 8], |a, n| a.map(|a| a.wrapping_shr(n))),
                (I16x8ShrU, [u16; 8], |a, n| a.map(|a| a.wrapping_shr(n))),
                (I32x4Shl, [i32; 4], |a, n| a.map(|a| a.wrapping_shl(n))),
                (I32x4ShrS, [i32; 4], |a, n| a.map(|a| a.wrapping_shr(n))),
                (I32x4ShrU, [u32; 4], |a, n| a.map(|a| a.wrapping_shr(n))),
                (I64x2Shl, [i64; 2], |a, n| a.map(|a| a.wrapping_shl(n))),
                (I64x2ShrS, [i64; 2], |a, n| a.map(|a| a.wrapping_shr(n))),
                (I64x2ShrU, [u64; 2], |a, n| a.map(|a| a.wrapping_shr(n))),
            }
            test {
                (I8x16AllTrue, [i8; 16], |a| u32::from(a.iter().all(|a| *a != 0))),
                (I8x16Bitmask, [i8; 16], |a| signs(a.map(|a| a < 0))),
                (I16x8AllTrue, [i16; 8], |a| u32::from(a.iter().all(|a| *a != 0))),
                (I16x8Bitmask, [i16; 8], |a| signs(a.map(|a| a < 0))),
                (I32x4AllTrue, [i32; 4], |a| u32::from(a.iter().all(|a| *a != 0))),
                (I32x4Bitmask, [i32; 4], |a| signs(a.map(|a| a < 0))),
                (I64x2AllTrue, [i64; 2], |a| u32::from(a.iter().all(|a| *a != 0))),
                (I64x2Bitmask, [i64; 2], |a| signs(a.map(|a| a < 0))),
                (V128AnyTrue, u128, |a| u32::from(a != 0)),
            }
            extract {
                (I8x16ExtractLaneS, [i8; 16], |a| i32::from(a)),
                (I8x16ExtractLaneU, [u8; 16], |a| u32::from(a)),
                (I16x8ExtractLaneS, [i16; 8], |a| i32::from(a)),
                (I16x8ExtractLaneU, [u16; 8], |a| u32::from(a)),
                (I32x4ExtractLane, [i32; 4], |a| a),
                (I64x2ExtractLane, [i64; 2], |a| a),
                (F32x4ExtractLane, [u32; 4], |a| a),
                (F64x2ExtractLane, [u64; 2], |a| a),
            }
            replace {
                (I8x16ReplaceLane, [u8; 16], u32, |v| v as u8),
                (I16x8ReplaceLane, [u16; 8], u32, |v| v as u16),
                (I32x4ReplaceLane, [u32; 4], u32, |v| v),
                (I64x2ReplaceLane, [u64; 2], u64, |v| v),
                (F32x4ReplaceLane, [u32; 4], u32, |v| v),
                (F64x2ReplaceLane, [u64; 2], u64, |v| v),
            }
            splat {
                (I8x16Splat, u32, |v| [v as u8; 16]),
                (I16x8Splat, u32, |v| [v as u16; 8]),
                (I32x4Splat, u32, |v| [v; 4]),
                (I64x2Splat, u64, |v| [v; 2]),
                (F32x4Splat, u32, |v| [v; 4]),
                (F64x2Splat, u64, |v| [v; 2]),
            }
            load {
                (V128Load8x8S, [i8; 8], |a| a.map(i16::from)),
                (V128Load8x8U, [u8; 8], |a| a.map(u16::from)),
                (V128Load16x4S, [i16; 4], |a| a.map(i32::from)),
                (V128Load16x4U, [u16; 4], |a| a.map(u32::from)),
                (V128Load32x2S, [i32; 2], |a| a.map(i64::from)),
                (V128Load32x2U, [u32; 2], |a| a.map(u64::from)),
                (V128Load8Splat, [u8; 1], |a| [a[0]; 16]),
                (V128Load16Splat, [u16; 1], |a| [a[0]; 8]),
                (V128Load32Splat, [u32; 1], |a| [a[0]; 4]),
                (V128Load64Splat, [u64; 1], |a| [a[0]; 2]),
                (V128Load32Zero, [u32; 1], |a| [a[0], 0, 0, 0]),
                (V128Load64Zero, [u64; 1], |a| [a[0], 0]),
            }
        }
    };
}
pub(crate) use vectors;

macro_rules! define {
    (
        un { $(($un:ident, $un_t:ty, |$ua:ident| $ue:expr),)* }
        bin { $(($bin:ident, $bin_t:ty, |$ba:ident, $bb:ident| $be:expr),)* }
        ter { $(($ter:ident, $ter_t:ty, |$ta:ident, $tb:ident, $tc:ident| $te:expr),)* }
        shift { $(($shift:ident, $shift_t:ty, |$sa:ident, $sn:ident| $se:expr),)* }
        test { $(($test:ident, $test_t:ty, |$xa:ident| $xe:expr),)* }
        extract { $(($extract:ident, $extract_t:ty, |$ea:ident| $ee:expr),)* }
        replace { $(($replace:ident, $replace_t:ty, $replace_v:ty, |$rv:ident| $re:expr),)* }
        splat { $(($splat:ident, $splat_v:ty, |$pv:ident| $pe:expr),)* }
        load { $(($load:ident, $load_t:ty, |$la:ident| $le:expr),)* }
    ) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(u8)]
        pub(crate) enum Un { $($un,)* $($splat,)* $($test,)* }
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(u8)]
        pub(crate) enum Bin { $($bin,)* $($shift,)* }
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(u8)]
        pub(crate) enum Ter { $($ter,)* }
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(u8)]
        #[allow(clippy::enum_variant_names)]
        pub(crate) enum Lane { $($extract,)* $($replace,)* }
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(u8)]
        pub(crate) enum Load { $($load,)* }

        impl Un {
            /// A scalar operand is in the low bits, and so is a scalar result.
            #[allow(clippy::unnecessary_cast)]
            pub(crate) fn run(self, a: u128) -> u128 {
                match self {
                    $(Self::$un => {
                        let $ua: $un_t = Vector::of(a);
                        Vector::bits($ue)
                    })*
                    $(Self::$splat => {
                        let $pv: $splat_v = Slot::get(a as u64);
                        Vector::bits($pe)
                    })*
                    $(Self::$test => {
                        let $xa: $test_t = Vector::of(a);
                        let result: u32 = $xe;
                        u128::from(result)
                    })*
                }
            }
        }

        impl Bin {
            #[allow(clippy::float_cmp)]
            pub(crate) fn run(self, a: u128, b: u128) -> u128 {
                match self {
                    $(Self::$bin => {
                        let ($ba, $bb): ($bin_t, $bin_t) = (Vector::of(a), Vector::of(b));
                        Vector::bits($be)
                    })*
                    $(Self::$shift => {
                        let ($sa, $sn): ($shift_t, u32) = (Vector::of(a), b as u32);
                        Vector::bits($se)
                    })*
                }
            }
        }

        impl Ter {
            pub(crate) fn run(self, a: u128, b: u128, c: u128) -> u128 {
                match self {
                    $(Self::$ter => {
                        let ($ta, $tb, $tc): ($ter_t, $ter_t, $ter_t) =
                            (Vector::of(a), Vector::of(b), Vector::of(c));
                        Vector::bits($te)
                    })*
                }
            }
        }

        impl Lane {
            /// The lane as a scalar, or the vector with `v` for it.
            #[allow(clippy::unnecessary_cast)]
            pub(crate) fn run(self, a: u128, v: u64, lane: u8) -> u128 {
                match self {
                    $(Self::$extract => {
                        let a: $extract_t = Vector::of(a);
                        let $ea = a[usize::from(lane)];
                        u128::from(Slot::put($ee))
                    })*
                    $(Self::$replace => {
                        let mut a: $replace_t = Vector::of(a);
                        let $rv: $replace_v = Slot::get(v);
                        a[usize::from(lane)] = $re;
                        a.bits()
                    })*
                }
            }
        }

        impl Load {
            pub(crate) fn run(self, bytes: &[u8], at: usize) -> Result<u128, Trap> {
                match self {
                    $(Self::$load => {
                        let size = <$load_t as Bytes>::SIZE;
                        let $la = <$load_t>::read(piece(bytes, at, size)?);
                        Ok(Vector::bits($le))
                    })*
                }
            }
        }
    };
}
vectors!(define);

fn piece(bytes: &[u8], at: usize, size: usize) -> Result<&[u8], Trap> {
    bytes
        .get(at..)
        .and_then(|rest| rest.get(..size))
        .ok_or(Trap::MemoryOutOfBounds)
}

/// A lane between a vector and the memory: its size and number in one byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Part(u8);

impl Part {
    /// Lane `lane` of those of `1 << log` bytes.
    pub(crate) fn new(log: u8, lane: u8) -> Self {
        Self(log << 4 | lane)
    }

    fn range(self) -> std::ops::Range<usize> {
        let size = 1 << (self.0 >> 4);
        let from = usize::from(self.0 & 15) * size;
        from..from + size
    }

    pub(crate) fn load(self, vector: u128, bytes: &[u8], at: usize) -> Result<u128, Trap> {
        let mut lanes = vector.to_le_bytes();
        let range = self.range();
        let from = piece(bytes, at, range.len())?;
        lanes[range].copy_from_slice(from);
        Ok(u128::from_le_bytes(lanes))
    }

    pub(crate) fn store(self, vector: u128, bytes: &mut [u8], at: usize) -> Result<(), Trap> {
        let range = self.range();
        bytes
            .get_mut(at..)
            .and_then(|rest| rest.get_mut(..range.len()))
            .ok_or(Trap::MemoryOutOfBounds)?
            .copy_from_slice(&vector.to_le_bytes()[range]);
        Ok(())
    }
}
