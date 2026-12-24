//! The inverse transforms (specification section 7.13). `L` columns (or rows) are transformed
//! together so that the compiler can use vector instructions. All arithmetic wraps: for a
//! conforming stream every value fits, and a hostile one only gets wrong samples.

mod steps;
use steps::*;

use crate::tables::*;

/// One-dimensional kernel.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kernel {
    Dct,
    Adst,
    Identity,
    Wht,
}

/// (column kernel, row kernel) of each transform type.
const KERNELS: [(Kernel, Kernel); 16] = {
    use Kernel::{Adst as A, Dct as D, Identity as I};
    [
        (D, D),
        (A, D),
        (D, A),
        (A, A),
        (A, D),
        (D, A),
        (A, A),
        (A, A),
        (A, A),
        (I, I),
        (D, I),
        (I, D),
        (A, I),
        (I, A),
        (A, I),
        (I, A),
    ]
};

const FLIP_UD: u16 = 1 << 4 | 1 << 6 | 1 << 8 | 1 << 14;
const FLIP_LR: u16 = 1 << 5 | 1 << 6 | 1 << 7 | 1 << 15;

#[inline(always)]
fn round12(x: i32) -> i32 {
    x.wrapping_add(2048) >> 12
}

/// `B( a, b, angle, 0 )`.
#[inline(always)]
fn bf<const N: usize, const L: usize>(
    t: &mut [[i32; L]; N],
    a: usize,
    b: usize,
    cos: i32,
    sin: i32,
) {
    let (x, y) = (t[a], t[b]);
    for l in 0..L {
        t[a][l] = round12(x[l].wrapping_mul(cos).wrapping_sub(y[l].wrapping_mul(sin)));
        t[b][l] = round12(x[l].wrapping_mul(sin).wrapping_add(y[l].wrapping_mul(cos)));
    }
}

/// `B( a, b, angle, 1 )`: the rotation, then the two exchanged.
#[inline(always)]
fn bf_flip<const N: usize, const L: usize>(
    t: &mut [[i32; L]; N],
    a: usize,
    b: usize,
    cos: i32,
    sin: i32,
) {
    bf(t, a, b, cos, sin);
    t.swap(a, b);
}

/// `H( a, b )` with the clamping range `lo..=hi`.
#[inline(always)]
fn had<const N: usize, const L: usize>(
    t: &mut [[i32; L]; N],
    a: usize,
    b: usize,
    lo: i32,
    hi: i32,
) {
    let (x, y) = (t[a], t[b]);
    for l in 0..L {
        t[a][l] = x[l].wrapping_add(y[l]).clamp(lo, hi);
        t[b][l] = x[l].wrapping_sub(y[l]).clamp(lo, hi);
    }
}

#[inline(always)]
fn neg<const L: usize>(v: [i32; L]) -> [i32; L] {
    v.map(i32::wrapping_neg)
}

fn iadst4<const L: usize>(t: &mut [[i32; L]; 4]) {
    #[allow(clippy::needless_range_loop)] // a lane across the four rows
    for l in 0..L {
        let (t0, t1, t2, t3) = (t[0][l], t[1][l], t[2][l], t[3][l]);
        let mut s0 = t0.wrapping_mul(1321);
        let mut s1 = t0.wrapping_mul(2482);
        let s2 = t1.wrapping_mul(3344);
        let s3 = t2.wrapping_mul(3803);
        let s4 = t2.wrapping_mul(1321);
        let s5 = t3.wrapping_mul(2482);
        let s6 = t3.wrapping_mul(3803);
        let b7 = t0.wrapping_sub(t2).wrapping_add(t3);
        s0 = s0.wrapping_add(s3).wrapping_add(s5);
        s1 = s1.wrapping_sub(s4).wrapping_sub(s6);
        t[0][l] = round12(s0.wrapping_add(s2));
        t[1][l] = round12(s1.wrapping_add(s2));
        t[2][l] = round12(b7.wrapping_mul(3344));
        t[3][l] = round12(s0.wrapping_add(s1).wrapping_sub(s2));
    }
}

fn identity<const N: usize, const L: usize>(t: &mut [[i32; L]; N]) {
    for row in t.iter_mut() {
        for v in row {
            *v = match N {
                4 => round12(v.wrapping_mul(5793)),
                8 => v.wrapping_mul(2),
                16 => round12(v.wrapping_mul(11586)),
                32 => v.wrapping_mul(4),
                _ => *v,
            };
        }
    }
}

fn wht<const L: usize>(t: &mut [[i32; L]; 4], shift: u32) {
    #[allow(clippy::needless_range_loop)] // a lane across the four rows
    for l in 0..L {
        let mut a = t[0][l] >> shift;
        let mut c = t[1][l] >> shift;
        let mut d = t[2][l] >> shift;
        let mut b = t[3][l] >> shift;
        a = a.wrapping_add(c);
        d = d.wrapping_sub(b);
        let e = a.wrapping_sub(d) >> 1;
        b = e.wrapping_sub(b);
        c = e.wrapping_sub(c);
        a = a.wrapping_sub(b);
        d = d.wrapping_add(c);
        (t[0][l], t[1][l], t[2][l], t[3][l]) = (a, b, c, d);
    }
}

/// What one pass over a group needs besides its data.
#[derive(Clone, Copy)]
struct Pass {
    kernel: Kernel,
    lo: i32,
    hi: i32,
    /// The WHT's pre-shift.
    wht_shift: u32,
}

/// Runs the pass over `t`, whose length is the transform size. `N` is that size.
macro_rules! kernel_fn {
    ($name:ident, $n:literal, $dct:ident, $adst:expr) => {
        #[inline(never)]
        fn $name<const L: usize>(t: &mut [[i32; L]; $n], p: Pass) {
            match p.kernel {
                Kernel::Dct => $dct(t, p.lo, p.hi),
                Kernel::Adst => {
                    let f: fn(&mut [[i32; L]; $n], Pass) = $adst;
                    f(t, p)
                }
                Kernel::Identity => identity(t),
                Kernel::Wht => {
                    if let Some(four) = t.first_chunk_mut::<4>() {
                        wht(four, p.wht_shift);
                    }
                }
            }
        }
    };
}
kernel_fn!(run4, 4, idct4, |t, _| iadst4(t));
kernel_fn!(run8, 8, idct8, |t, p| iadst8(t, p.lo, p.hi));
kernel_fn!(run16, 16, idct16, |t, p| iadst16(t, p.lo, p.hi));
kernel_fn!(run32, 32, idct32, |_, _| {});
kernel_fn!(run64, 64, idct64, |_, _| {});

/// The row transforms of `rows` rows of coefficients, `L` at a time, into `out` (`w` wide).
#[allow(clippy::too_many_arguments)]
fn row_pass<const N: usize, const L: usize>(
    run: fn(&mut [[i32; L]; N], Pass),
    pass: Pass,
    coeffs: &[i32],
    cw: usize,
    rows: usize,
    rect: bool,
    shift: u32,
    col_range: i32,
    out: &mut [i32],
) {
    let mut i = 0;
    while i < rows {
        let mut t = [[0i32; L]; N];
        for l in 0..L {
            let src = &coeffs[(i + l) * cw..(i + l + 1) * cw];
            for (dst, &v) in t.iter_mut().zip(src) {
                dst[l] = v;
            }
        }
        if rect {
            for v in t.iter_mut().flatten() {
                *v = round12(v.wrapping_mul(2896));
            }
        }
        run(&mut t, pass);
        let round = (1i32 << shift) >> 1;
        for l in 0..L {
            let dst = &mut out[(i + l) * N..(i + l + 1) * N];
            for (d, v) in dst.iter_mut().zip(&t) {
                *d = (v[l].wrapping_add(round) >> shift).clamp(-col_range, col_range - 1);
            }
        }
        i += L;
    }
}

/// The column transforms of a `w` wide, `N` high block, added to `dst`.
#[allow(clippy::too_many_arguments)]
fn col_pass<const N: usize, const L: usize>(
    run: fn(&mut [[i32; L]; N], Pass),
    pass: Pass,
    rows: &[i32],
    w: usize,
    shift: u32,
    flip_ud: bool,
    flip_lr: bool,
    dst: &mut [u16],
    stride: usize,
    max: i32,
) {
    let mut j = 0;
    while j < w {
        let mut t = [[0i32; L]; N];
        for (i, v) in t.iter_mut().enumerate() {
            v.copy_from_slice(&rows[i * w + j..i * w + j + L]);
        }
        run(&mut t, pass);
        let round = (1i32 << shift) >> 1;
        for (i, v) in t.iter().enumerate() {
            let y = if flip_ud { N - 1 - i } else { i };
            let mut r = v.map(|v| v.wrapping_add(round) >> shift);
            let x = if flip_lr {
                r.reverse();
                w - j - L
            } else {
                j
            };
            for (d, r) in dst[y * stride + x..][..L].iter_mut().zip(r) {
                *d = i32::from(*d).saturating_add(r).clamp(0, max) as u16;
            }
        }
        j += L;
    }
}

/// A block to reconstruct.
pub(crate) struct Block {
    pub tx_size: usize,
    pub tx_type: usize,
    pub lossless: bool,
    pub bit_depth: u32,
    /// Coefficient rows from the top that are not all zero (at least 1).
    pub rows: usize,
    /// The block holds nothing but its DC coefficient.
    pub dc_only: bool,
}

/// The 2D inverse transform of `coeffs` (the dequantized coefficients, `min(w, 32)` a row),
/// added to the prediction in `dst`. `scratch` holds `w * h` values.
pub(crate) fn inverse_add(
    b: &Block,
    coeffs: &[i32],
    scratch: &mut [i32; 4096],
    dst: &mut [u16],
    stride: usize,
) {
    let tx = b.tx_size;
    let log2w = u32::from(TX_WIDTH_LOG2[tx]);
    let log2h = u32::from(TX_HEIGHT_LOG2[tx]);
    let (w, h) = (1usize << log2w, 1usize << log2h);
    let max = (1i32 << b.bit_depth) - 1;
    let row_shift = if b.lossless {
        0
    } else {
        [0, 1, 2, 2, 2, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2][tx]
    };
    let col_shift = if b.lossless { 0 } else { 4 };
    let row_range = 1i32 << (b.bit_depth + 7);
    let col_range = 1i32 << ((b.bit_depth + 6).max(16) - 1);
    let rect = log2w.abs_diff(log2h) == 1;

    if b.dc_only && b.tx_type == 0 && !b.lossless {
        let mut v = coeffs[0];
        if rect {
            v = round12(v.wrapping_mul(2896));
        }
        v = round12(v.wrapping_mul(2896)).clamp(-row_range, row_range - 1);
        v = (v.wrapping_add((1 << row_shift) >> 1) >> row_shift).clamp(-col_range, col_range - 1);
        v = round12(v.wrapping_mul(2896)).clamp(-col_range, col_range - 1);
        v = v.wrapping_add(8) >> 4;
        for row in dst.chunks_mut(stride).take(h) {
            for d in &mut row[..w] {
                *d = i32::from(*d).saturating_add(v).clamp(0, max) as u16;
            }
        }
        return;
    }

    let (col, row) = if b.lossless {
        (Kernel::Wht, Kernel::Wht)
    } else {
        KERNELS[b.tx_type]
    };
    let row_pass_of = Pass {
        kernel: row,
        lo: -row_range,
        hi: row_range - 1,
        wht_shift: 2,
    };
    let col_pass_of = Pass {
        kernel: col,
        lo: -col_range,
        hi: col_range - 1,
        wht_shift: 0,
    };
    let cw = w.min(32);
    let lanes = if h == 4 { 4 } else { 8 };
    let rows = b.rows.min(h.min(32)).next_multiple_of(lanes);
    let out = &mut scratch[..w * h];
    out[rows * w..].fill(0);
    macro_rules! rows_of {
        ($run:ident) => {
            if lanes == 4 {
                row_pass(
                    $run::<4>,
                    row_pass_of,
                    coeffs,
                    cw,
                    rows,
                    rect,
                    row_shift,
                    col_range,
                    out,
                )
            } else {
                row_pass(
                    $run::<8>,
                    row_pass_of,
                    coeffs,
                    cw,
                    rows,
                    rect,
                    row_shift,
                    col_range,
                    out,
                )
            }
        };
    }
    match w {
        4 => rows_of!(run4),
        8 => rows_of!(run8),
        16 => rows_of!(run16),
        32 => rows_of!(run32),
        _ => rows_of!(run64),
    }
    let flip_ud = FLIP_UD >> b.tx_type & 1 != 0 && !b.lossless;
    let flip_lr = FLIP_LR >> b.tx_type & 1 != 0 && !b.lossless;
    macro_rules! cols_of {
        ($run:ident) => {
            if w == 4 {
                col_pass(
                    $run::<4>,
                    col_pass_of,
                    out,
                    w,
                    col_shift,
                    flip_ud,
                    flip_lr,
                    dst,
                    stride,
                    max,
                )
            } else {
                col_pass(
                    $run::<8>,
                    col_pass_of,
                    out,
                    w,
                    col_shift,
                    flip_ud,
                    flip_lr,
                    dst,
                    stride,
                    max,
                )
            }
        };
    }
    match h {
        4 => cols_of!(run4),
        8 => cols_of!(run8),
        16 => cols_of!(run16),
        32 => cols_of!(run32),
        _ => cols_of!(run64),
    }
}
