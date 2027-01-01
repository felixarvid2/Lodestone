//! CSS Color 4/5 colour functions beyond `rgb()`/`hsl()`: `hwb()`, `lab()`, `lch()`, `oklab()`,
//! `oklch()` (modern space-separated syntax only), `color-mix()` and `light-dark()`.
//!
//! Colours are parsed to a [`Raw`] value in their native space (components may be `none`), and
//! converted to sRGB for painting. Matrices and transfer functions are the CSS Color 4 sample
//! code (Lab/LCH are D50 and adapted to D65 with Bradford; OKLab goes through LMS).
//!
//! `color()` takes the predefined spaces srgb, srgb-linear, display-p3, display-p3-linear,
//! a98-rgb, prophoto-rgb, rec2020, xyz, xyz-d50 and xyz-d65. A colour outside the sRGB gamut is
//! mapped into it with the CSS gamut mapping algorithm (Color 4 §13.2, OKLCH chroma reduction).
//!
//! `light-dark(<color>, <color>)` (CSS Color Adjust 1 §2.2) is the first colour when the used
//! colour scheme is light and the second when it is dark. Its value depends on the element, so
//! a colour that contains it is kept as tokens and resolved at computed-value time with
//! [`resolve_deferred`], like a relative colour with `currentcolor` as origin.
//!
//! **Deviations:** In `color-mix()` a `none` component
//! is carried over only when the operand is already in the mixing space; an operand in another
//! space converts with `none` read as 0. `hsl()`/`hwb()` mixing clips an out-of-gamut colour to
//! sRGB first. A colour expression containing system colours, `currentcolor`
//! or `light-dark()` is resolved at computed-value time. Relative
//! colour syntax (`rgb()`, `hsl()`, `hwb()`, `lab()`, `lch()`, `oklab()`,
//! `oklch()` and `color()` with `from`) takes the channel keywords as numbers, also inside
//! math functions. Math functions are components of the other forms too, and percentages of
//! `color-mix()`; hue math accepts angles as a distinct dimension. A relative colour with
//! `currentcolor` as origin is kept as tokens and resolved against the element's `color` at
//! used-value time (background and border colours inherit it unresolved). Legacy comma syntax
//! for the new functions and mixing spaces other than srgb, srgb-linear, lab, lch, oklab, oklch, hsl and hwb are invalid.

#![allow(clippy::excessive_precision)] // CSS Color 4 sample-code constants, kept verbatim

use crate::attr::is_math;
use crate::calc::{CalcValue, parse_math};
use crate::tokenizer::Token;
use crate::values::{parse_hue, parse_legacy_function, parse_legacy_or_named};

/// Maximum nesting of `color-mix()` inside `color-mix()`.
const MAX_MIX_DEPTH: usize = 8;
/// Maximum nesting of `light-dark()` inside `light-dark()` (or any other colour function).
const MAX_LIGHT_DARK_DEPTH: usize = 8;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Space {
    Srgb,
    SrgbLinear,
    Lab,
    Lch,
    Oklab,
    Oklch,
    Hsl,
    Hwb,
    /// The predefined spaces of `color()`.
    DisplayP3,
    DisplayP3Linear,
    A98Rgb,
    ProphotoRgb,
    Rec2020,
    XyzD50,
    XyzD65,
}

impl Space {
    /// Index of the hue component for polar spaces.
    fn hue_index(self) -> Option<usize> {
        match self {
            Space::Hsl | Space::Hwb => Some(0),
            Space::Lch | Space::Oklch => Some(2),
            _ => None,
        }
    }
}

/// A colour in its native space. Units: srgb/srgb-linear 0..1; lab L 0..100; oklab L 0..1;
/// lch/oklch hue in degrees; hsl and hwb saturation, lightness, whiteness, blackness 0..100.
/// `None` is the `none` keyword.
#[derive(Copy, Clone, Debug)]
pub(crate) struct Raw {
    pub space: Space,
    pub c: [Option<f64>; 3],
    pub a: Option<f64>,
}

impl Raw {
    pub(crate) fn srgb8(r: u8, g: u8, b: u8, a: u8) -> Raw {
        Raw {
            space: Space::Srgb,
            c: [
                Some(f64::from(r) / 255.0),
                Some(f64::from(g) / 255.0),
                Some(f64::from(b) / 255.0),
            ],
            a: Some(f64::from(a) / 255.0),
        }
    }

    /// Converts to a clipped, rounded sRGB `[r, g, b, a]`.
    pub(crate) fn to_rgba8(self) -> [u8; 4] {
        let lin = gamut_map(to_linear(&self));
        let q = |v: f64| (encode(v).clamp(0.0, 1.0) * 255.0).round() as u8;
        let a = (self.a.unwrap_or(0.0).clamp(0.0, 1.0) * 255.0).round() as u8;
        [q(lin[0]), q(lin[1]), q(lin[2]), a]
    }
}

type M3 = [[f64; 3]; 3];

/// Maps linear-light sRGB `lin` into the sRGB gamut with the CSS gamut mapping algorithm
/// (Color 4 §13.2): lightness 1 or above is white and 0 or below black, otherwise the OKLCH
/// chroma is reduced until the clipped colour is within a just noticeable difference.
fn gamut_map(lin: [f64; 3]) -> [f64; 3] {
    const JND: f64 = 0.02;
    const EPSILON: f64 = 0.0001;
    let in_gamut = |c: [f64; 3]| c.iter().all(|v| (-1e-6..=1.0 + 1e-6).contains(v));
    let clip = |c: [f64; 3]| c.map(|v| v.clamp(0.0, 1.0));
    if lin.iter().any(|v| !v.is_finite()) {
        return clip(lin.map(|v| if v.is_nan() { 0.0 } else { v }));
    }
    if in_gamut(lin) {
        return clip(lin);
    }
    let [l, a, b] = linear_to_oklab(lin);
    if l >= 1.0 {
        return [1.0; 3];
    }
    if l <= 0.0 {
        return [0.0; 3];
    }
    let (chroma, hue) = (a.hypot(b), b.atan2(a));
    let at = |c: f64| oklab_to_linear(l, c * hue.cos(), c * hue.sin());
    let delta = |clipped: [f64; 3], cur: [f64; 3]| {
        let (x, y) = (linear_to_oklab(clipped), linear_to_oklab(cur));
        ((x[0] - y[0]).powi(2) + (x[1] - y[1]).powi(2) + (x[2] - y[2]).powi(2)).sqrt()
    };
    let clipped = clip(lin);
    if delta(clipped, lin) < JND {
        return clipped;
    }
    let (mut min, mut max, mut min_in_gamut) = (0.0, chroma, true);
    let mut best = clipped;
    while max - min > EPSILON {
        let c = (min + max) / 2.0;
        let cur = at(c);
        if min_in_gamut && in_gamut(cur) {
            min = c;
            continue;
        }
        let clipped = clip(cur);
        let e = delta(clipped, cur);
        if e < JND {
            best = clipped;
            if JND - e < EPSILON {
                return clipped;
            }
            min_in_gamut = false;
            min = c;
        } else {
            max = c;
        }
    }
    best
}

fn mul(m: &M3, v: [f64; 3]) -> [f64; 3] {
    [
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    ]
}

const LIN_TO_XYZ: M3 = [
    [0.41239079926595934, 0.357584339383878, 0.1804807884018343],
    [0.21263900587151027, 0.715168678767756, 0.07219231536073371],
    [0.01933081871559182, 0.11919477979462598, 0.9505321522496607],
];
const XYZ_TO_LIN: M3 = [
    [3.2409699419045226, -1.537383177570094, -0.4986107602930034],
    [-0.9692436362808796, 1.8759675015077202, 0.04155505740717559],
    [
        0.05563007969699366,
        -0.20397695888897652,
        1.0569715142428786,
    ],
];
const D65_TO_D50: M3 = [
    [
        1.0479298208405488,
        0.022946793341019088,
        -0.05019222954313557,
    ],
    [
        0.029627815688159344,
        0.990434484573249,
        -0.01707382502938514,
    ],
    [
        -0.009243058152591178,
        0.015055144896577895,
        0.7518742899580008,
    ],
];
const D50_TO_D65: M3 = [
    [
        0.9554734527042182,
        -0.023098536874261423,
        0.0632593086610217,
    ],
    [
        -0.028369706963208136,
        1.0099954580058226,
        0.021041398966943008,
    ],
    [
        0.012314001688319899,
        -0.020507696433477912,
        1.3303659366080753,
    ],
];
const XYZ_TO_LMS: M3 = [
    [0.8190224379967030, 0.3619062600528904, -0.1288737815209879],
    [0.0329836539323885, 0.9292868615863434, 0.0361446663506424],
    [0.0481771893596242, 0.2642395317527308, 0.6335478284694309],
];
const LMS_TO_OKLAB: M3 = [
    [0.2104542683093140, 0.7936177747023054, -0.0040720430116193],
    [1.9779985324311684, -2.4285922420485799, 0.4505937096174110],
    [0.0259040424655478, 0.7827717124575296, -0.8086757549230774],
];
const OKLAB_TO_LMS: M3 = [
    [1.0, 0.3963377773761749, 0.2158037573099136],
    [1.0, -0.1055613458156586, -0.0638541728258133],
    [1.0, -0.0894841775298119, -1.2914855480194092],
];
const LMS_TO_XYZ: M3 = [
    [1.2268798758459243, -0.5578149944602171, 0.2813910456659647],
    [-0.0405757452148008, 1.1122868032803170, -0.0717110580655164],
    [-0.0763729366746601, -0.4214933324022432, 1.5869240198367816],
];

const D50_WHITE: [f64; 3] = [0.3457 / 0.3585, 1.0, (1.0 - 0.3457 - 0.3585) / 0.3585];
const EPS: f64 = 216.0 / 24389.0;
const KAPPA: f64 = 24389.0 / 27.0;

/// sRGB transfer function, extended to negative values by odd symmetry.
fn decode(v: f64) -> f64 {
    let a = v.abs();
    let l = if a <= 0.04045 {
        a / 12.92
    } else {
        ((a + 0.055) / 1.055).powf(2.4)
    };
    l.copysign(v)
}

fn encode(v: f64) -> f64 {
    let a = v.abs();
    let e = if a > 0.0031308 {
        1.055 * a.powf(1.0 / 2.4) - 0.055
    } else {
        12.92 * a
    };
    e.copysign(v)
}

fn hsl_to_srgb(h: f64, s: f64, l: f64) -> [f64; 3] {
    let h = h.rem_euclid(360.0);
    let (s, l) = (s.clamp(0.0, 1.0), l.clamp(0.0, 1.0));
    let f = |n: f64| {
        let k = (n + h / 30.0).rem_euclid(12.0);
        l - s * l.min(1.0 - l) * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    };
    [f(0.0), f(8.0), f(4.0)]
}

fn lab_to_linear(l: f64, a: f64, b: f64) -> [f64; 3] {
    let f1 = (l + 16.0) / 116.0;
    let f0 = a / 500.0 + f1;
    let f2 = f1 - b / 200.0;
    let cube = |f: f64| {
        if f * f * f > EPS {
            f * f * f
        } else {
            (116.0 * f - 16.0) / KAPPA
        }
    };
    let y = if l > KAPPA * EPS {
        f1 * f1 * f1
    } else {
        l / KAPPA
    };
    let xyz = [
        cube(f0) * D50_WHITE[0],
        y * D50_WHITE[1],
        cube(f2) * D50_WHITE[2],
    ];
    mul(&XYZ_TO_LIN, mul(&D50_TO_D65, xyz))
}

fn linear_to_lab(lin: [f64; 3]) -> [f64; 3] {
    let xyz = mul(&D65_TO_D50, mul(&LIN_TO_XYZ, lin));
    let f = |v: f64| {
        if v > EPS {
            v.cbrt()
        } else {
            (KAPPA * v + 16.0) / 116.0
        }
    };
    let (f0, f1, f2) = (
        f(xyz[0] / D50_WHITE[0]),
        f(xyz[1] / D50_WHITE[1]),
        f(xyz[2] / D50_WHITE[2]),
    );
    [116.0 * f1 - 16.0, 500.0 * (f0 - f1), 200.0 * (f1 - f2)]
}

fn oklab_to_linear(l: f64, a: f64, b: f64) -> [f64; 3] {
    let lms = mul(&OKLAB_TO_LMS, [l, a, b]).map(|v| v * v * v);
    mul(&XYZ_TO_LIN, mul(&LMS_TO_XYZ, lms))
}

fn linear_to_oklab(lin: [f64; 3]) -> [f64; 3] {
    let lms = mul(&XYZ_TO_LMS, mul(&LIN_TO_XYZ, lin)).map(f64::cbrt);
    mul(&LMS_TO_OKLAB, lms)
}

fn polar_to_rect(c: f64, h: f64) -> (f64, f64) {
    let r = h.to_radians();
    (c * r.cos(), c * r.sin())
}

/// Converts to linear-light sRGB (unclipped); `none` reads as 0.
fn to_linear(r: &Raw) -> [f64; 3] {
    let c = r.c.map(|v| v.unwrap_or(0.0));
    match r.space {
        Space::SrgbLinear => c,
        Space::Srgb => c.map(decode),
        Space::Hsl => hsl_to_srgb(c[0], c[1] / 100.0, c[2] / 100.0).map(decode),
        Space::Hwb => {
            let (w, b) = (
                c[1].clamp(0.0, 100.0) / 100.0,
                c[2].clamp(0.0, 100.0) / 100.0,
            );
            if w + b >= 1.0 {
                let g = decode(w / (w + b));
                [g, g, g]
            } else {
                hsl_to_srgb(c[0], 1.0, 0.5).map(|v| decode(v * (1.0 - w - b) + w))
            }
        }
        Space::Lab => lab_to_linear(c[0], c[1], c[2]),
        Space::Lch => {
            let (a, b) = polar_to_rect(c[1], c[2]);
            lab_to_linear(c[0], a, b)
        }
        Space::Oklab => oklab_to_linear(c[0], c[1], c[2]),
        Space::Oklch => {
            let (a, b) = polar_to_rect(c[1], c[2]);
            oklab_to_linear(c[0], a, b)
        }
        Space::XyzD65 => mul(&XYZ_TO_LIN, c),
        Space::XyzD50 => mul(&XYZ_TO_LIN, mul(&D50_TO_D65, c)),
        Space::DisplayP3
        | Space::DisplayP3Linear
        | Space::A98Rgb
        | Space::ProphotoRgb
        | Space::Rec2020 => {
            let p = predefined(r.space);
            let lin = c.map(|v| (p.decode)(v));
            let xyz = mul(&p.to_xyz, lin);
            mul(&XYZ_TO_LIN, if p.d50 { mul(&D50_TO_D65, xyz) } else { xyz })
        }
    }
}

/// A predefined RGB space of `color()`: its linear-light matrix to XYZ (D65, or D50 for
/// ProPhoto) and its transfer function.
struct Predefined {
    to_xyz: M3,
    d50: bool,
    decode: fn(f64) -> f64,
    encode: fn(f64) -> f64,
}

fn same(v: f64) -> f64 {
    v
}

fn a98_decode(v: f64) -> f64 {
    v.abs().powf(563.0 / 256.0).copysign(v)
}
fn a98_encode(v: f64) -> f64 {
    v.abs().powf(256.0 / 563.0).copysign(v)
}
fn prophoto_decode(v: f64) -> f64 {
    let a = v.abs();
    (if a <= 16.0 / 512.0 {
        a / 16.0
    } else {
        a.powf(1.8)
    })
    .copysign(v)
}
fn prophoto_encode(v: f64) -> f64 {
    let a = v.abs();
    (if a < 1.0 / 512.0 {
        a * 16.0
    } else {
        a.powf(1.0 / 1.8)
    })
    .copysign(v)
}
/// CSS Color 4 gives `rec2020` a pure 2.4 power transfer function (not the BT.2020 curve).
fn rec2020_decode(v: f64) -> f64 {
    v.abs().powf(2.4).copysign(v)
}
fn rec2020_encode(v: f64) -> f64 {
    v.abs().powf(1.0 / 2.4).copysign(v)
}

/// The parameters of a predefined RGB `space` (CSS Color 4 §10, sample code constants).
fn predefined(space: Space) -> Predefined {
    match space {
        Space::DisplayP3 | Space::DisplayP3Linear => Predefined {
            to_xyz: [
                [0.4865709486482162, 0.26566769316909306, 0.1982172852343625],
                [0.2289745640697488, 0.6917385218365064, 0.079286914093745],
                [0.0, 0.04511338185890264, 1.043944368900976],
            ],
            d50: false,
            decode: if space == Space::DisplayP3 {
                decode
            } else {
                same
            },
            encode: if space == Space::DisplayP3 {
                encode
            } else {
                same
            },
        },
        Space::A98Rgb => Predefined {
            to_xyz: [
                [0.5766690429101305, 0.1855582379065463, 0.1882286462349947],
                [0.29734497525053605, 0.6273635662554661, 0.0752914584939978],
                [0.02703136138641234, 0.07068885253582723, 0.9913375368376388],
            ],
            d50: false,
            decode: a98_decode,
            encode: a98_encode,
        },
        Space::ProphotoRgb => Predefined {
            to_xyz: [
                [0.7977604896723027, 0.13518583717574031, 0.0313493495815248],
                [
                    0.2880711282292934,
                    0.7118432178101014,
                    0.00008565396060525902,
                ],
                [0.0, 0.0, 0.8251046025104601],
            ],
            d50: true,
            decode: prophoto_decode,
            encode: prophoto_encode,
        },
        _ => Predefined {
            to_xyz: [
                [0.6369580483012914, 0.14461690358620832, 0.1688809751641721],
                [0.2627002120112671, 0.6779980715188708, 0.05930171646986196],
                [0.0, 0.028072693049087428, 1.0609850577107909],
            ],
            d50: false,
            decode: rec2020_decode,
            encode: rec2020_encode,
        },
    }
}

fn inverse(m: &M3) -> M3 {
    let c = |r: usize, k: usize| {
        let (r1, r2, k1, k2) = ((r + 1) % 3, (r + 2) % 3, (k + 1) % 3, (k + 2) % 3);
        m[r1][k1] * m[r2][k2] - m[r1][k2] * m[r2][k1]
    };
    let det = m[0][0] * c(0, 0) + m[0][1] * c(0, 1) + m[0][2] * c(0, 2);
    let mut out = [[0.0; 3]; 3];
    for (i, row) in out.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = c(j, i) / det;
        }
    }
    out
}

/// Native components of `r` in `space`; a hue that is powerless after conversion is `None`.
fn to_space(r: &Raw, space: Space) -> [Option<f64>; 3] {
    if r.space == space {
        return r.c;
    }
    let lin = to_linear(r);
    let some = |v: [f64; 3]| v.map(Some);
    let polar = |l: f64, a: f64, b: f64, eps: f64| {
        let c = a.hypot(b);
        let h = (c > eps).then(|| b.atan2(a).to_degrees().rem_euclid(360.0));
        [Some(l), Some(c), h]
    };
    match space {
        Space::SrgbLinear => some(lin),
        Space::Srgb => some(lin.map(encode)),
        Space::Lab => some(linear_to_lab(lin)),
        Space::Lch => {
            let [l, a, b] = linear_to_lab(lin);
            polar(l, a, b, 0.0015)
        }
        Space::Oklab => some(linear_to_oklab(lin)),
        Space::Oklch => {
            let [l, a, b] = linear_to_oklab(lin);
            polar(l, a, b, 0.000004)
        }
        Space::XyzD65 => some(mul(&LIN_TO_XYZ, lin)),
        Space::XyzD50 => some(mul(&D65_TO_D50, mul(&LIN_TO_XYZ, lin))),
        Space::DisplayP3
        | Space::DisplayP3Linear
        | Space::A98Rgb
        | Space::ProphotoRgb
        | Space::Rec2020 => {
            let p = predefined(space);
            let xyz = mul(&LIN_TO_XYZ, lin);
            let xyz = if p.d50 { mul(&D65_TO_D50, xyz) } else { xyz };
            some(mul(&inverse(&p.to_xyz), xyz).map(p.encode))
        }
        Space::Hsl | Space::Hwb => {
            let [r, g, b] = lin.map(|v| encode(v).clamp(0.0, 1.0));
            let (max, min) = (r.max(g).max(b), r.min(g).min(b));
            let d = max - min;
            let hue = if d == 0.0 {
                None
            } else {
                let h = if max == r {
                    (g - b) / d + if g < b { 6.0 } else { 0.0 }
                } else if max == g {
                    (b - r) / d + 2.0
                } else {
                    (r - g) / d + 4.0
                };
                Some(h * 60.0)
            };
            if space == Space::Hsl {
                let l = (max + min) / 2.0;
                let s = if d == 0.0 || l == 0.0 || l == 1.0 {
                    0.0
                } else {
                    (max - l) / l.min(1.0 - l)
                };
                [
                    if s == 0.0 { None } else { hue },
                    Some(s * 100.0),
                    Some(l * 100.0),
                ]
            } else {
                [hue, Some(min * 100.0), Some((1.0 - max) * 100.0)]
            }
        }
    }
}

// ---- parsing -------------------------------------------------------------------------------

fn is_none(t: &Token) -> bool {
    matches!(t, Token::Ident(i) if i.eq_ignore_ascii_case("none"))
}

fn hue(t: &Token) -> Option<Option<f64>> {
    if is_none(t) {
        return Some(None);
    }
    parse_hue(t)
        .filter(|h| h.is_finite())
        .map(|h| Some(h.rem_euclid(360.0)))
}

/// `none`, a number, or a percentage scaled so that 100% is `pct_ref`; clamped to `[lo, hi]`.
fn scaled(t: &Token, pct_ref: f64, lo: f64, hi: f64) -> Option<Option<f64>> {
    match t {
        _ if is_none(t) => Some(None),
        Token::Number { value, .. } if value.is_finite() => Some(Some(value.clamp(lo, hi))),
        Token::Percentage(p) if p.is_finite() => Some(Some((p / 100.0 * pct_ref).clamp(lo, hi))),
        _ => None,
    }
}

fn parse_modern(name: &str, inner: &[Token]) -> Option<Raw> {
    if inner
        .iter()
        .any(|t| matches!(t, Token::Comma | Token::Function(_)))
    {
        return None;
    }
    let (ch, alpha): (&[Token], Option<&Token>) =
        match inner.iter().position(|t| matches!(t, Token::Delim('/'))) {
            Some(s) if inner.len() == s + 2 => (&inner[..s], inner.get(s + 1)),
            Some(_) => return None,
            None => (inner, None),
        };
    if ch.len() != 3 {
        return None;
    }
    let a = match alpha {
        None => Some(1.0),
        Some(t) => scaled(t, 1.0, 0.0, 1.0)?,
    };
    let big = f64::MAX;
    let (space, c) = match name {
        "hwb" => (
            Space::Hwb,
            [
                hue(&ch[0])?,
                scaled(&ch[1], 100.0, 0.0, 100.0)?,
                scaled(&ch[2], 100.0, 0.0, 100.0)?,
            ],
        ),
        "lab" => (
            Space::Lab,
            [
                scaled(&ch[0], 100.0, 0.0, 100.0)?,
                scaled(&ch[1], 125.0, -big, big)?,
                scaled(&ch[2], 125.0, -big, big)?,
            ],
        ),
        "lch" => (
            Space::Lch,
            [
                scaled(&ch[0], 100.0, 0.0, 100.0)?,
                scaled(&ch[1], 150.0, 0.0, big)?,
                hue(&ch[2])?,
            ],
        ),
        "oklab" => (
            Space::Oklab,
            [
                scaled(&ch[0], 1.0, 0.0, 1.0)?,
                scaled(&ch[1], 0.4, -big, big)?,
                scaled(&ch[2], 0.4, -big, big)?,
            ],
        ),
        "oklch" => (
            Space::Oklch,
            [
                scaled(&ch[0], 1.0, 0.0, 1.0)?,
                scaled(&ch[1], 0.4, 0.0, big)?,
                hue(&ch[2])?,
            ],
        ),
        _ => return None,
    };
    Some(Raw { space, c, a })
}

fn predefined_space(name: &str) -> Option<Space> {
    Some(match name {
        "srgb" => Space::Srgb,
        "srgb-linear" => Space::SrgbLinear,
        "display-p3" => Space::DisplayP3,
        "display-p3-linear" => Space::DisplayP3Linear,
        "a98-rgb" => Space::A98Rgb,
        "prophoto-rgb" => Space::ProphotoRgb,
        "rec2020" => Space::Rec2020,
        "xyz" | "xyz-d65" => Space::XyzD65,
        "xyz-d50" => Space::XyzD50,
        _ => return None,
    })
}

/// `color(<space> c1 c2 c3 [/ alpha]?)` with a predefined space (Color 4 §10). Numbers are
/// taken as they are and 100% is 1; values are not clamped (out-of-gamut colours are mapped
/// when painted). Relative colours use parse_relative.
fn parse_color_function(inner: &[Token]) -> Option<Raw> {
    let Token::Ident(name) = inner.first()? else {
        return None;
    };
    let space = predefined_space(&name.to_ascii_lowercase())?;
    let rest = &inner[1..];
    if rest
        .iter()
        .any(|t| matches!(t, Token::Comma | Token::Function(_)))
    {
        return None;
    }
    let (ch, alpha): (&[Token], Option<&Token>) =
        match rest.iter().position(|t| matches!(t, Token::Delim('/'))) {
            Some(s) if rest.len() == s + 2 => (&rest[..s], rest.get(s + 1)),
            Some(_) => return None,
            None => (rest, None),
        };
    if ch.len() != 3 {
        return None;
    }
    let a = match alpha {
        None => Some(1.0),
        Some(t) => scaled(t, 1.0, 0.0, 1.0)?,
    };
    let big = f64::MAX;
    let c = [
        scaled(&ch[0], 1.0, -big, big)?,
        scaled(&ch[1], 1.0, -big, big)?,
        scaled(&ch[2], 1.0, -big, big)?,
    ];
    Some(Raw { space, c, a })
}

/// Index of the `RParen` matching the `Function` token at `toks[0]`.
fn matching_rparen(toks: &[Token]) -> Option<usize> {
    let mut depth = 0usize;
    for (i, t) in toks.iter().enumerate() {
        match t {
            Token::Function(_) | Token::LParen => depth += 1,
            Token::RParen => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// `inner` with each math function outside nested functions replaced by the number or percentage
/// it is (`hsl(240 calc(1 * 7%) 11%)`): `Some(None)` when there is none, `None` when one is
/// anything else.
fn fold_math(inner: &[Token]) -> Option<Option<Vec<Token>>> {
    let math = |t: &Token| matches!(t, Token::Function(f) if is_math(f));
    if !inner.iter().any(math) {
        return Some(None);
    }
    let finite = |v: f64| {
        if v.is_nan() {
            0.0
        } else {
            v.clamp(f64::from(f32::MIN), f64::from(f32::MAX))
        }
    };
    let mut out = Vec::with_capacity(inner.len());
    let mut i = 0;
    while i < inner.len() {
        let n = match &inner[i] {
            Token::Function(_) | Token::LParen => matching_rparen(&inner[i..])? + 1,
            _ => 1,
        };
        let item = &inner[i..i + n];
        if math(&inner[i]) {
            out.push(match parse_math(item)? {
                CalcValue::Number(value) => Token::Number {
                    value: finite(value),
                    is_int: false,
                },
                CalcValue::Dim(c) => Token::Percentage(finite(c.percentage()?)),
                _ => return None,
            });
        } else {
            out.extend_from_slice(item);
        }
        i += n;
    }
    Some(Some(out))
}

/// Parses any colour except `currentcolor` at the start of `toks`; returns it and the tokens
/// consumed. `light-dark()` is resolved for a light used colour scheme.
pub(crate) fn parse_raw(toks: &[Token], depth: usize) -> Option<(Raw, usize)> {
    parse_raw_with(toks, depth, None, false)
}

/// Like [`parse_raw`]; `current` is what `currentcolor` means (as the origin of a relative
/// colour or as a `light-dark()` arm) and `dark` the used colour scheme `light-dark()` picks.
fn parse_raw_with(
    toks: &[Token],
    depth: usize,
    current: Option<Raw>,
    dark: bool,
) -> Option<(Raw, usize)> {
    if let Token::Ident(i) = toks.first()? {
        if i.eq_ignore_ascii_case("currentcolor") {
            return Some((current?, 1));
        }
        if let Some(c) = crate::values::system_color(i, dark) {
            return Some((Raw::srgb8(c.r, c.g, c.b, c.a), 1));
        }
    }
    let Token::Function(name) = toks.first()? else {
        return parse_legacy_or_named(toks);
    };
    let end = matching_rparen(toks)?;
    let inner = &toks[1..end];
    let name = name.to_ascii_lowercase();
    if is_relative(&name, inner) {
        return Some((
            parse_relative(&name, &inner[1..], depth, current, dark)?,
            end + 1,
        ));
    }
    let folded = fold_math(inner)?;
    let inner = folded.as_deref().unwrap_or(inner);
    let raw = match name.as_str() {
        "color-mix" => parse_color_mix(inner, depth, current, dark)?,
        "light-dark" => parse_light_dark(inner, depth, current, dark)?,
        "hwb" | "lab" | "lch" | "oklab" | "oklch" => parse_modern(&name, inner)?,
        "color" => parse_color_function(inner)?,
        _ => parse_legacy_function(&name, inner)?,
    };
    Some((raw, end + 1))
}

/// `light-dark(<color>, <color>)`: the first arm for a light used colour scheme, the second for
/// a dark one. An arm is parsed as a colour; a plain `currentcolor` is `current` (which a
/// relative colour's origin supplies).
fn parse_light_dark(
    inner: &[Token],
    depth: usize,
    current: Option<Raw>,
    dark: bool,
) -> Option<Raw> {
    if depth >= MAX_LIGHT_DARK_DEPTH {
        return None;
    }
    let (light, dark_arm) = split_two(inner)?;
    // Both arms are parsed, so a colour is invalid when either arm is: `light-dark()` is a
    // colour function, not a conditional on the value's validity.
    let arm = |toks: &[Token]| {
        if let [Token::Ident(i)] = toks
            && i.eq_ignore_ascii_case("currentcolor")
        {
            return current;
        }
        let (raw, n) = parse_raw_with(toks, depth + 1, current, dark)?;
        (n == toks.len()).then_some(raw)
    };
    let (light_raw, dark_raw) = (arm(light)?, arm(dark_arm)?);
    Some(if dark { dark_raw } else { light_raw })
}

/// Splits `toks` at its single top-level comma into the two arms of a `light-dark()`.
fn split_two(toks: &[Token]) -> Option<(&[Token], &[Token])> {
    let (mut level, mut comma) = (0usize, None);
    for (i, t) in toks.iter().enumerate() {
        match t {
            Token::Function(_) | Token::LParen => level += 1,
            Token::RParen => level = level.checked_sub(1)?,
            Token::Comma if level == 0 && comma.replace(i).is_some() => return None,
            _ => {}
        }
    }
    let comma = comma?;
    Some((&toks[..comma], &toks[comma + 1..]))
}

/// Most tokens of a deferred colour (a relative colour with a `currentcolor` origin, or a
/// colour that contains `light-dark()`) kept for computed-value resolution.
const MAX_DEFERRED_TOKENS: usize = 256;
/// Most nested relative colours (the origin of one is another).
const MAX_RELATIVE_DEPTH: usize = 8;

fn is_relative(name: &str, inner: &[Token]) -> bool {
    matches!(
        name,
        "rgb" | "rgba" | "hsl" | "hsla" | "hwb" | "lab" | "lch" | "oklab" | "oklch" | "color"
    ) && matches!(inner.first(), Some(Token::Ident(i)) if i.eq_ignore_ascii_case("from"))
}

/// Include every nested operand but do not capture later shorthand components.
pub(crate) fn contextual_len(toks: &[Token]) -> Option<usize> {
    let len = match toks.first()? {
        Token::Function(_) => matching_rparen(toks)? + 1,
        Token::Ident(_) => 1,
        _ => return None,
    };
    toks[..len]
        .iter()
        .any(|t| match t {
            Token::Function(n) => n.eq_ignore_ascii_case("light-dark"),
            Token::Ident(n) => {
                n.eq_ignore_ascii_case("currentcolor")
                    || crate::values::system_color(n, false).is_some()
            }
            _ => false,
        })
        .then_some(len)
}

/// Validate the entire expression including unselected scheme arms before deferral.
#[inline(never)]
pub(crate) fn deferred_colour(toks: &[Token]) -> Option<Vec<Token>> {
    if toks.len() > MAX_DEFERRED_TOKENS {
        return None;
    }
    resolve_deferred(toks, [0, 0, 0, 255], false)?;
    Some(toks.to_vec())
}

/// Resolve an expression from [`deferred_colour`] for the
/// element colour `current` and used colour scheme `dark`.
#[inline(never)]
pub(crate) fn resolve_deferred(toks: &[Token], current: [u8; 4], dark: bool) -> Option<[u8; 4]> {
    let [r, g, b, a] = current;
    let (raw, _) = parse_raw_with(toks, 0, Some(Raw::srgb8(r, g, b, a)), dark)?;
    Some(raw.to_rgba8())
}

/// Splits `toks` into top-level items: a function call with its arguments is one item.
fn split_items(toks: &[Token]) -> Option<Vec<&[Token]>> {
    let mut items = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        let n = match &toks[i] {
            Token::Function(_) | Token::LParen => matching_rparen(&toks[i..])? + 1,
            Token::Comma | Token::RParen => return None,
            _ => 1,
        };
        items.push(&toks[i..i + n]);
        i += n;
    }
    Some(items)
}

/// A component of a relative colour: `none`, a keyword, a number or percentage (a hue may be an
/// angle), or a math function over numbers, percentages and the keywords. `pct_ref` is the
/// value of 100%.
struct Channel<'a> {
    keywords: &'a [(&'static str, f64)],
    pct_ref: f64,
    lo: f64,
    hi: f64,
    hue: bool,
}

impl Channel<'_> {
    #[inline(never)]
    fn eval(&self, item: &[Token]) -> Option<Option<f64>> {
        let keyword = |t: &Token| match t {
            Token::Ident(i) => self
                .keywords
                .iter()
                .find(|(k, _)| i.eq_ignore_ascii_case(k))
                .map(|(_, v)| *v),
            _ => None,
        };
        let v = match item {
            [t] if is_none(t) => return Some(None),
            [t] if keyword(t).is_some() => keyword(t)?,
            [Token::Number { value, .. }] => *value,
            [Token::Percentage(p)] if !self.hue => p / 100.0 * self.pct_ref,
            [t @ Token::Dimension { .. }] if self.hue => parse_hue(t)?,
            [Token::Function(_), ..] => {
                // Reuse calc's dimension algebra with one canonical unit (degrees).
                // Reject lengths first. The channel h is a number, not an angle:
                // calc(h + 1turn) must not type-check.
                let mut subst = Vec::with_capacity(item.len());
                for t in item {
                    subst.push(if let Some(value) = keyword(t) {
                        Token::Number {
                            value,
                            is_int: false,
                        }
                    } else if self.hue && matches!(t, Token::Dimension { .. }) {
                        Token::Dimension {
                            value: parse_hue(t)?,
                            unit: "px".into(),
                            is_int: false,
                        }
                    } else if self.hue && matches!(t, Token::Percentage(_)) {
                        return None;
                    } else {
                        t.clone()
                    });
                }
                match parse_math(&subst)? {
                    CalcValue::Number(n) => n,
                    CalcValue::Dim(c) if self.hue && c.is_plain() && !c.has_percent() => c.value.px,
                    CalcValue::Dim(c) if !self.hue => c.percentage()? / 100.0 * self.pct_ref,
                    CalcValue::Angle(a) if self.hue => a,
                    _ => return None,
                }
            }
            _ => return None,
        };
        if v.is_nan() {
            return Some(Some(0.0));
        }
        Some(Some(if self.hue && v.is_finite() {
            v.rem_euclid(360.0)
        } else {
            v.clamp(self.lo, self.hi)
        }))
    }
}

/// `<fn>(from <color> c1 c2 c3 [/ alpha]?)` (Color 5 §4): the origin colour is converted to the
/// function's space and its channels are available as keywords (`r g b`, `h s l`, `h w b`,
/// `l a b`, `l c h`, `x y z`, and `alpha` everywhere) in each component, also inside math
/// functions. `inner` is what follows `from`. A `none` origin channel reads as 0. Angles inside
/// math functions are not supported (hue arithmetic uses plain numbers).
#[inline(never)]
fn parse_relative(
    name: &str,
    inner: &[Token],
    depth: usize,
    current: Option<Raw>,
    dark: bool,
) -> Option<Raw> {
    if depth >= MAX_RELATIVE_DEPTH {
        return None;
    }
    let (origin, n) = match inner.first()? {
        Token::Ident(i) if i.eq_ignore_ascii_case("currentcolor") => (current?, 1),
        _ => parse_raw_with(inner, depth + 1, current, dark)?,
    };
    let items = split_items(&inner[n..])?;
    let (ch, alpha): (&[&[Token]], Option<&[Token]>) =
        match items.iter().position(|i| matches!(i, [Token::Delim('/')])) {
            Some(s) if items.len() == s + 2 => (&items[..s], Some(items[s + 1])),
            Some(_) => return None,
            None => (&items[..], None),
        };
    let (space, names): (Space, [&'static str; 3]) = match name {
        "rgb" | "rgba" => (Space::Srgb, ["r", "g", "b"]),
        "hsl" | "hsla" => (Space::Hsl, ["h", "s", "l"]),
        "hwb" => (Space::Hwb, ["h", "w", "b"]),
        "lab" => (Space::Lab, ["l", "a", "b"]),
        "lch" => (Space::Lch, ["l", "c", "h"]),
        "oklab" => (Space::Oklab, ["l", "a", "b"]),
        "oklch" => (Space::Oklch, ["l", "c", "h"]),
        "color" => {
            let [Token::Ident(sp)] = *ch.first()? else {
                return None;
            };
            match sp.to_ascii_lowercase().as_str() {
                "srgb" => (Space::Srgb, ["r", "g", "b"]),
                "srgb-linear" => (Space::SrgbLinear, ["r", "g", "b"]),
                "display-p3" => (Space::DisplayP3, ["r", "g", "b"]),
                "display-p3-linear" => (Space::DisplayP3Linear, ["r", "g", "b"]),
                "a98-rgb" => (Space::A98Rgb, ["r", "g", "b"]),
                "prophoto-rgb" => (Space::ProphotoRgb, ["r", "g", "b"]),
                "rec2020" => (Space::Rec2020, ["r", "g", "b"]),
                "xyz" | "xyz-d65" => (Space::XyzD65, ["x", "y", "z"]),
                "xyz-d50" => (Space::XyzD50, ["x", "y", "z"]),
                _ => return None,
            }
        }
        _ => return None,
    };
    let ch = if name == "color" { &ch[1..] } else { ch };
    if ch.len() != 3 {
        return None;
    }
    let o = to_space(&origin, space).map(|v| v.unwrap_or(0.0));
    let oa = origin.a.unwrap_or(0.0).clamp(0.0, 1.0);
    // `rgb()` components are 0..255; everything else uses the unit of its `Raw` components.
    let k = if matches!(name, "rgb" | "rgba") {
        255.0
    } else {
        1.0
    };
    let big = f64::MAX;
    let mut keywords: Vec<(&'static str, f64)> = (0..3).map(|i| (names[i], o[i] * k)).collect();
    keywords.push(("alpha", oa));
    // (percentage reference, lo, hi, is a hue) per component.
    let spec: [(f64, f64, f64, bool); 3] = match name {
        "rgb" | "rgba" => [(255.0, 0.0, 255.0, false); 3],
        "hsl" | "hsla" | "hwb" => [
            (360.0, 0.0, 360.0, true),
            (100.0, 0.0, 100.0, false),
            (100.0, 0.0, 100.0, false),
        ],
        "lab" => [
            (100.0, 0.0, 100.0, false),
            (125.0, -big, big, false),
            (125.0, -big, big, false),
        ],
        "lch" => [
            (100.0, 0.0, 100.0, false),
            (150.0, 0.0, big, false),
            (360.0, 0.0, 360.0, true),
        ],
        "oklab" => [
            (1.0, 0.0, 1.0, false),
            (0.4, -big, big, false),
            (0.4, -big, big, false),
        ],
        "oklch" => [
            (1.0, 0.0, 1.0, false),
            (0.4, 0.0, big, false),
            (360.0, 0.0, 360.0, true),
        ],
        _ => [(1.0, -big, big, false); 3],
    };
    let mut c = [None; 3];
    for i in 0..3 {
        let (pct_ref, lo, hi, hue) = spec[i];
        let chan = Channel {
            keywords: &keywords,
            pct_ref,
            lo,
            hi,
            hue,
        };
        c[i] = chan.eval(ch[i])?.map(|v| v / k);
    }
    let a = match alpha {
        None => Some(oa),
        Some(item) => Channel {
            keywords: &keywords,
            pct_ref: 1.0,
            lo: 0.0,
            hi: 1.0,
            hue: false,
        }
        .eval(item)?,
    };
    Some(Raw { space, c, a })
}

fn parse_color_mix(inner: &[Token], depth: usize, current: Option<Raw>, dark: bool) -> Option<Raw> {
    if depth >= MAX_MIX_DEPTH {
        return None;
    }
    // Split on top-level commas.
    let mut groups: Vec<&[Token]> = Vec::new();
    let (mut start, mut level) = (0usize, 0usize);
    for (i, t) in inner.iter().enumerate() {
        match t {
            Token::Function(_) | Token::LParen => level += 1,
            Token::RParen => level = level.checked_sub(1)?,
            Token::Comma if level == 0 => {
                groups.push(&inner[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    groups.push(&inner[start..]);
    if groups.len() != 3 {
        return None;
    }
    // `in <space> [<method> hue]?`
    let head = groups[0];
    let GradientInterpolation(space, method) = GradientInterpolation::parse(head)?;
    let (c1, p1) = parse_mix_item(groups[1], depth, current, dark)?;
    let (c2, p2) = parse_mix_item(groups[2], depth, current, dark)?;
    // Percentage normalisation (Color 5 §3.1).
    let (p1, p2) = match (p1, p2) {
        (None, None) => (50.0, 50.0),
        (Some(a), None) => (a, 100.0 - a),
        (None, Some(b)) => (100.0 - b, b),
        (Some(a), Some(b)) => (a, b),
    };
    let sum = p1 + p2;
    if sum <= 0.0 || !sum.is_finite() {
        return None;
    }
    let alpha_mult = if sum < 100.0 { sum / 100.0 } else { 1.0 };
    Some(mix(&c1, &c2, space, method, p1 / sum, p2 / sum, alpha_mult))
}

/// One `<color> <percentage>?` or `<percentage> <color>` operand of `color-mix()`.
fn parse_mix_item(
    toks: &[Token],
    depth: usize,
    current: Option<Raw>,
    dark: bool,
) -> Option<(Raw, Option<f64>)> {
    let pct = |t: &Token| match t {
        Token::Percentage(p) if (0.0..=100.0).contains(p) => Some(*p),
        _ => None,
    };
    if let Some(p) = toks.first().and_then(pct) {
        let (c, n) = parse_raw_with(&toks[1..], depth + 1, current, dark)?;
        return (n == toks.len() - 1).then_some((c, Some(p)));
    }
    let (c, n) = parse_raw_with(toks, depth + 1, current, dark)?;
    match toks.len() - n {
        0 => Some((c, None)),
        1 => pct(&toks[n]).map(|p| (c, Some(p))),
        _ => None,
    }
}

#[derive(Copy, Clone, Debug, PartialEq)]
enum Method {
    Shorter,
    Longer,
    Increasing,
    Decreasing,
}

fn mix(a: &Raw, b: &Raw, space: Space, method: Method, p1: f64, p2: f64, alpha_mult: f64) -> Raw {
    let (ca, cb) = (to_space(a, space), to_space(b, space));
    // A missing component takes the other colour's value.
    let carry = |x: Option<f64>, y: Option<f64>| match (x, y) {
        (Some(_), Some(_)) => (x, y),
        (Some(v), None) | (None, Some(v)) => (Some(v), Some(v)),
        (None, None) => (None, None),
    };
    let (aa, ab) = carry(a.a, b.a);
    let (wa, wb) = (
        aa.unwrap_or(1.0).clamp(0.0, 1.0),
        ab.unwrap_or(1.0).clamp(0.0, 1.0),
    );
    let alpha = wa * p1 + wb * p2;
    let mut out = [None; 3];
    for (i, o) in out.iter_mut().enumerate() {
        let (x, y) = carry(ca[i], cb[i]);
        let (Some(mut x), Some(mut y)) = (x, y) else {
            continue;
        };
        *o = Some(if space.hue_index() == Some(i) {
            match method {
                Method::Shorter => {
                    let d = y - x;
                    if d > 180.0 {
                        x += 360.0;
                    } else if d < -180.0 {
                        y += 360.0;
                    }
                }
                Method::Longer => {
                    let d = y - x;
                    if 0.0 < d && d < 180.0 {
                        x += 360.0;
                    } else if -180.0 < d && d <= 0.0 {
                        y += 360.0;
                    }
                }
                Method::Increasing => {
                    if y < x {
                        y += 360.0;
                    }
                }
                Method::Decreasing => {
                    if x < y {
                        x += 360.0;
                    }
                }
            }
            (x * p1 + y * p2).rem_euclid(360.0)
        } else if alpha > 0.0 {
            (x * wa * p1 + y * wb * p2) / alpha
        } else {
            x * p1 + y * p2
        });
    }
    Raw {
        space,
        c: out,
        a: aa.map(|_| alpha * alpha_mult),
    }
}

/// A validated CSS color interpolation method shared by image gradients
/// and color-mix. The rasterizer samples this between resolved color stops.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct GradientInterpolation(Space, Method);

impl GradientInterpolation {
    pub(crate) fn parse(head: &[Token]) -> Option<Self> {
        let word = |t: &Token| match t {
            Token::Ident(i) => Some(i.to_ascii_lowercase()),
            _ => None,
        };
        if head.len() < 2 || word(&head[0])? != "in" {
            return None;
        }
        let space = match word(&head[1])?.as_str() {
            "lab" => Space::Lab,
            "lch" => Space::Lch,
            "oklab" => Space::Oklab,
            "oklch" => Space::Oklch,
            "hsl" => Space::Hsl,
            "hwb" => Space::Hwb,
            name => predefined_space(name)?,
        };
        let method = match head.len() {
            2 => Method::Shorter,
            4 if space.hue_index().is_some() && word(&head[3])? == "hue" => {
                match word(&head[2])?.as_str() {
                    "shorter" => Method::Shorter,
                    "longer" => Method::Longer,
                    "increasing" => Method::Increasing,
                    "decreasing" => Method::Decreasing,
                    _ => return None,
                }
            }
            _ => return None,
        };

        Some(Self(space, method))
    }

    pub(crate) fn css(self) -> String {
        let space = match self.0 {
            Space::Srgb => "srgb",
            Space::SrgbLinear => "srgb-linear",
            Space::Lab => "lab",
            Space::Lch => "lch",
            Space::Oklab => "oklab",
            Space::Oklch => "oklch",
            Space::Hsl => "hsl",
            Space::Hwb => "hwb",
            Space::DisplayP3 => "display-p3",
            Space::DisplayP3Linear => "display-p3-linear",
            Space::A98Rgb => "a98-rgb",
            Space::ProphotoRgb => "prophoto-rgb",
            Space::Rec2020 => "rec2020",
            Space::XyzD50 => "xyz-d50",
            Space::XyzD65 => "xyz-d65",
        };
        let hue = match self.1 {
            Method::Shorter => "",
            Method::Longer => " longer hue",
            Method::Increasing => " increasing hue",
            Method::Decreasing => " decreasing hue",
        };
        format!("in {space}{hue}")
    }

    pub fn sample(self, a: crate::Color, b: crate::Color, t: f32) -> crate::Color {
        let raw = |c: crate::Color| Raw::srgb8(c.r, c.g, c.b, c.a);
        let t = f64::from(t.clamp(0.0, 1.0));
        let [r, g, b, a] = mix(&raw(a), &raw(b), self.0, self.1, 1.0 - t, t, 1.0).to_rgba8();
        crate::Color { r, g, b, a }
    }
}

#[cfg(test)]
mod tests {
    use crate::Color;
    use crate::tokenizer::{Token, tokenize};
    use crate::values::{ColorValue, parse_color};

    fn col(s: &str) -> Option<[u8; 4]> {
        let toks: Vec<_> = tokenize(s)
            .into_iter()
            .filter(|t| !matches!(t, Token::Whitespace))
            .collect();
        match parse_color(&toks)? {
            (ColorValue::Color(Color { r, g, b, a }), n) if n == toks.len() => Some([r, g, b, a]),
            _ => None,
        }
    }

    fn near(s: &str, want: [u8; 4], tol: i32) {
        let got = col(s).unwrap_or_else(|| panic!("{s} did not parse"));
        for i in 0..4 {
            assert!(
                (i32::from(got[i]) - i32::from(want[i])).abs() <= tol,
                "{s}: got {got:?}, want {want:?}"
            );
        }
    }

    #[test]
    fn known_conversions() {
        near("oklch(62.8% 0.2577 29.23)", [255, 0, 0, 255], 2);
        near("oklch(0.628 0.2577 29.23deg)", [255, 0, 0, 255], 2);
        near("lab(54.29% 80.8 69.89)", [255, 0, 0, 255], 2);
        // The D65 lab values of red, read against the D50 white: close, not exact.
        near("lab(53.24% 80.09 67.2)", [255, 0, 0, 255], 8);
        near("lch(54.29% 106.84 40.85)", [255, 0, 0, 255], 2);
        near("oklab(62.8% 0.2249 0.1258)", [255, 0, 0, 255], 2);
        near("oklab(1 0 0)", [255, 255, 255, 255], 1);
        near("lab(100% 0 0)", [255, 255, 255, 255], 1);
        near("lab(0 0 0)", [0, 0, 0, 255], 1);
        near("lab(50% 0 0)", [119, 119, 119, 255], 2);
        near("hwb(120 0% 0%)", [0, 255, 0, 255], 0);
        near("hwb(0 0% 0%)", [255, 0, 0, 255], 0);
        near("hwb(0.5turn 0% 0%)", [0, 255, 255, 255], 0);
        near("hwb(240deg 20% 20%)", [51, 51, 204, 255], 1);
        // Whiteness plus blackness of 100% or more is a normalised gray.
        near("hwb(0 60% 60%)", [128, 128, 128, 255], 0);
        near("hwb(0 100% 100%)", [128, 128, 128, 255], 0);
        near("hwb(200grad 0 0)", [0, 255, 255, 255], 0);
        assert!(col("oklch(0.7 0.1 3.14159rad)").is_some());
    }

    #[test]
    fn none_alpha_and_clipping() {
        near("hwb(none 0% 0%)", [255, 0, 0, 255], 0);
        near("lab(none none none)", [0, 0, 0, 255], 0);
        near("oklch(none none none)", [0, 0, 0, 255], 0);
        near("hwb(120 0% 0% / 50%)", [0, 255, 0, 128], 0);
        near("hwb(120 0% 0% / 0.25)", [0, 255, 0, 64], 0);
        near("hwb(120 0% 0% / none)", [0, 255, 0, 0], 0);
        near("lab(50% 0 0 / 2)", [119, 119, 119, 255], 2);
        // Out of gamut is clipped per channel, not rejected.
        let c = col("oklch(0.7 0.4 150)").unwrap();
        assert_eq!(c[3], 255);
        assert_eq!(col("oklab(2 0 0)"), col("oklab(1 0 0)"));
        near("lch(150% 0 0)", [255, 255, 255, 255], 1);
        near("lch(50% -10 0)", [119, 119, 119, 255], 2);
        // 100% is the reference range (125 for lab a/b).
        assert_eq!(col("lab(50% 100% 0)"), col("lab(50% 125 0)"));
        assert_eq!(col("lch(50% 100% 0)"), col("lch(50% 150 0)"));
        assert_eq!(col("oklab(50% 100% 0)"), col("oklab(50% 0.4 0)"));
        assert_eq!(col("oklch(50% 100% 0)"), col("oklch(50% 0.4 0)"));
    }

    #[test]
    fn color_function_spaces() {
        near("color(srgb 1 0 0)", [255, 0, 0, 255], 0);
        near("color(srgb 100% 0% 0% / 50%)", [255, 0, 0, 128], 0);
        near("color(srgb none 1 0 / none)", [0, 255, 0, 0], 0);
        near("color(srgb-linear 1 1 1)", [255, 255, 255, 255], 0);
        near("color(srgb-linear 0.5 0.5 0.5)", [188, 188, 188, 255], 1);
        near("color(display-p3 1 1 1)", [255, 255, 255, 255], 1);
        near("color(display-p3-linear 1 1 1)", [255, 255, 255, 255], 1);
        near("color(a98-rgb 1 1 1)", [255, 255, 255, 255], 1);
        near("color(prophoto-rgb 1 1 1)", [255, 255, 255, 255], 1);
        near("color(rec2020 1 1 1)", [255, 255, 255, 255], 1);
        near("color(xyz 0.9505 1 1.089)", [255, 255, 255, 255], 1);
        near("color(xyz-d65 0.9505 1 1.089)", [255, 255, 255, 255], 1);
        near("color(xyz-d50 0.9642 1 0.8251)", [255, 255, 255, 255], 1);
        // Mid grays: sRGB-transfer spaces agree, rec2020 is pure gamma 2.4.
        near("color(display-p3 0.5 0.5 0.5)", [128, 128, 128, 255], 1);
        near(
            "color(rec2020 0.8104265 0.8104265 0.8104265)",
            [204, 204, 204, 255],
            1,
        );
        // A mix with a `color()` operand converts it to the mixing space.
        near(
            "color-mix(in srgb, color(srgb 1 0 0), blue)",
            [128, 0, 128, 255],
            1,
        );
        // Display P3 green in the sRGB gamut (CSS Color 4 §10.2).
        near(
            "color(display-p3 26.374% 59.085% 16.434%)",
            [0, 153, 0, 255],
            1,
        );
        assert_eq!(col("COLOR(SRGB 0 1 0)"), col("color(srgb 0 1 0)"));
        // Inverse conversions (used when mixing) round-trip.
        let m = super::predefined(super::Space::Rec2020).to_xyz;
        let i = super::inverse(&m);
        let v = super::mul(&i, super::mul(&m, [0.2, 0.5, 0.9]));
        assert!(
            (v[0] - 0.2).abs() < 1e-9 && (v[1] - 0.5).abs() < 1e-9 && (v[2] - 0.9).abs() < 1e-9
        );
    }

    #[test]
    fn out_of_gamut_is_mapped_not_clipped() {
        // Lightness 100% is white and 0% black whatever the chroma (Color 4 §13.2).
        near("lch(100% 110 60)", [255, 255, 255, 255], 0);
        near("oklch(1 0.4 30)", [255, 255, 255, 255], 0);
        near("oklch(0 0.4 30)", [0, 0, 0, 255], 0);
        // A saturated P3 green maps to a green, not a channel-wise clip.
        let c = col("color(display-p3 0 1 0)").unwrap();
        assert!(c[1] > 200 && c[0] < 120 && c[2] < 120, "{c:?}");
        // Huge and non-finite components cannot panic.
        for s in [
            "color(srgb 1e300 -1e300 1e308)",
            "lab(50% 1e308 -1e308)",
            "color(xyz 1e308 1e308 1e308)",
        ] {
            assert!(col(s).is_some(), "{s}");
        }
    }

    #[test]
    fn relative_hue_math_preserves_angle_types() {
        for angle in ["0.5turn - 60deg", "2.09439510239rad", "60deg * 2", "120deg"] {
            near(
                &format!("hsl(from red calc({angle}) s l)"),
                [0, 255, 0, 255],
                1,
            );
        }
    }

    #[test]
    fn relative_colours() {
        near("rgb(from red r g b)", [255, 0, 0, 255], 0);
        near("rgb(from #102030 b g r)", [0x30, 0x20, 0x10, 255], 0);
        near("rgb(from #102030 r g b / 50%)", [0x10, 0x20, 0x30, 128], 0);
        near(
            "rgb(from rgb(10 20 30 / 0.5) r g b / alpha)",
            [10, 20, 30, 128],
            0,
        );
        near("rgb(from red 0 g calc(r / 2))", [0, 0, 128, 255], 1);
        near("rgb(from red r calc(g + 100) 0)", [255, 100, 0, 255], 0);
        near("rgb(from red 300 -5 b)", [255, 0, 0, 255], 0);
        near("rgb(from white calc(r * 2) 0 0)", [255, 0, 0, 255], 0);
        near("rgb(from red 50% 0 0)", [128, 0, 0, 255], 0);
        near("rgb(from blue none g b)", [0, 0, 255, 255], 0);
        near("hsl(from red h s l)", [255, 0, 0, 255], 1);
        near("hsl(from red calc(h + 120) s l)", [0, 255, 0, 255], 1);
        near("hsl(from red h s calc(l / 2))", [128, 0, 0, 255], 1);
        near("hwb(from red h w b)", [255, 0, 0, 255], 1);
        near("hwb(from red h 50% b)", [255, 128, 128, 255], 1);
        near("lab(from red l a b)", [255, 0, 0, 255], 2);
        near("lch(from #0000ff l c calc(h + 0))", [0, 0, 255, 255], 3);
        near("oklab(from #00ff00 l a b)", [0, 255, 0, 255], 2);
        near("oklch(from #336699 l c h)", [0x33, 0x66, 0x99, 255], 2);
        near("oklch(from #336699 calc(l * 0) c h)", [0, 0, 0, 255], 0);
        near("color(from red srgb r g b)", [255, 0, 0, 255], 0);
        near("color(from red srgb g r b)", [0, 255, 0, 255], 0);
        near("color(from red xyz x y z)", [255, 0, 0, 255], 2);
        near(
            "color(from #123456 display-p3 r g b)",
            [0x12, 0x34, 0x56, 255],
            2,
        );
        // The origin may itself be relative; a keyword is case-insensitive.
        near("rgb(from rgb(from red b g r) R G B)", [0, 0, 255, 255], 0);
        near(
            "rgb(from color-mix(in srgb, red, blue) r g b)",
            [128, 0, 128, 255],
            1,
        );
    }

    #[test]
    fn relative_currentcolor_is_deferred() {
        let toks: Vec<_> = tokenize("rgb(from currentcolor b g r)")
            .into_iter()
            .filter(|t| !matches!(t, Token::Whitespace))
            .collect();
        let (c, n) = parse_color(&toks).unwrap();
        assert_eq!(n, toks.len());
        let got = c.resolve(
            Color {
                r: 1,
                g: 2,
                b: 3,
                a: 255,
            },
            false,
        );
        assert_eq!((got.r, got.g, got.b), (3, 2, 1));
        let got = c.resolve(
            Color {
                r: 9,
                g: 8,
                b: 7,
                a: 255,
            },
            false,
        );
        assert_eq!((got.r, got.g, got.b), (7, 8, 9));
        // It cannot be mixed, since the mix would have to defer it too.
        assert_eq!(
            col("color-mix(in srgb, rgb(from currentcolor r g b), blue)"),
            None
        );
        assert_eq!(col("rgb(from currentcolor r g b)"), None);
    }

    #[test]
    fn invalid_relative_forms() {
        for bad in [
            "rgb(from r g b)",
            "rgb(from red r g)",
            "rgb(from red r g b b)",
            "rgb(from red r g b /)",
            "rgb(from red r g b / alpha alpha)",
            "rgb(from red, r, g, b)",
            "rgb(from red x g b)",
            "rgb(from red h g b)",
            "hsl(from red r g b)",
            "hsl(from red calc(h + 1turn) s l)",
            "hsl(from red calc(10px) s l)",
            "lab(from red l a)",
            "lab(from red l a b c)",
            "lch(from red l c 50%)",
            "color(from red r g b)",
            "color(from red foo r g b)",
            "color(from red xyz r g b)",
            "rgb(from red r g calc(b + 1deg))",
            "rgb(from red r g calc(x))",
            "rgb(from notacolour r g b)",
            "rgb(from from r g b)",
        ] {
            assert_eq!(col(bad), None, "{bad}");
        }
    }

    #[test]
    fn relative_nesting_is_capped() {
        let mut s = String::from("red");
        for _ in 0..30 {
            s = format!("rgb(from {s} r g b)");
        }
        assert_eq!(col(&s), None);
        let mut s = String::from("currentcolor");
        for _ in 0..30 {
            s = format!("rgb(from {s} r g b)");
        }
        assert_eq!(col(&s), None);
    }

    #[test]
    fn invalid_forms() {
        for bad in [
            "hwb(120, 0%, 0%)",
            "lab(50%, 0, 0)",
            "lab(50% 0)",
            "lab(50% 0 0 0)",
            "lab(50% 0 0 /)",
            "lab(50% 0 0 / 1 1)",
            "lab(red 0 0)",
            "lab(50% 0 0deg)",
            "lch(50% 0 50%)",
            "oklch(0.5 0.1)",
            "color(srgb 1 0)",
            "color(srgb 1 0 0 0)",
            "color(srgb, 1, 0, 0)",
            "color(foo 1 0 0)",
            "color(srgb 1 0 0deg)",
            "color(srgb 1 0 0 /)",
            "color(display-p3)",
            "color()",
            "hwb()",
        ] {
            assert_eq!(col(bad), None, "{bad}");
        }
    }

    #[test]
    fn math_functions_as_components() {
        for (a, b) in [
            // Discord's palette.
            ("hsl(240 calc(1*7.143%) 10.98%/1)", "hsl(240 7.143% 10.98%)"),
            ("hsl(0 calc( 1*0%) 98.431%/1)", "hsl(0 0% 98.431%)"),
            (
                "hsla(calc(100 + 20), 50%, min(40%, 60%), calc(1/2))",
                "hsl(120 50% 40% / 0.5)",
            ),
            ("rgb(calc(200 / 2), max(1, 20), 30)", "rgb(100 20 30)"),
            ("rgb(calc(50% + 10%) 0% 0%)", "rgb(60% 0% 0%)"),
            ("hwb(calc(60 * 2) 10% calc(10% * 2))", "hwb(120 10% 20%)"),
            ("lab(calc(50) 10 clamp(0, 5, 9))", "lab(50 10 5)"),
            ("rgb(clamp(10, 20, 30) 0 0)", "rgb(20 0 0)"),
            ("rgb(clamp(none, 30, 33) 0 0)", "rgb(30 0 0)"),
            ("rgb(clamp(none, 33, 30) 0 0)", "rgb(30 0 0)"),
            ("rgb(clamp(30, 33, none) 0 0)", "rgb(33 0 0)"),
            ("rgb(clamp(33, 30, none) 0 0)", "rgb(33 0 0)"),
            ("rgb(clamp(none, 30, none) 0 0)", "rgb(30 0 0)"),
            ("rgb(from red clamp(r, 30, 300) g b)", "rgb(from red r g b)"),
            ("rgb(from red clamp(30, 300, r) g b)", "rgb(from red r g b)"),
            (
                "rgb(from red clamp(3, r, r + 30) g b)",
                "rgb(from red r g b)",
            ),
            (
                "rgb(from red clamp(r - 30, r, 300) g b)",
                "rgb(from red r g b)",
            ),
            ("rgb(from red clamp(3, r, none) g b)", "rgb(from red r g b)"),
            (
                "rgb(from red clamp(r, 30, none) g b)",
                "rgb(from red r g b)",
            ),
            (
                "rgb(from red clamp(none, r, 300) g b)",
                "rgb(from red r g b)",
            ),
            (
                "rgb(from red clamp(none, r, r + 30) g b)",
                "rgb(from red r g b)",
            ),
            (
                "oklch(0.5 calc(0.1 + 0.05) 40 / calc(100% - 40%))",
                "oklch(0.5 0.15 40 / 60%)",
            ),
            (
                "color(srgb calc(1 / 4) calc(50%) 1)",
                "color(srgb 0.25 50% 1)",
            ),
            (
                "color-mix(in oklab, hsl(240 calc(1*7%) 11%) calc(20% + 5%), #fff)",
                "color-mix(in oklab, hsl(240 7% 11%) 25%, #fff)",
            ),
        ] {
            let want = col(b);
            assert!(want.is_some(), "{b}");
            assert_eq!(col(a), want, "{a}");
        }
        for bad in [
            "rgb(calc(1px) 0 0)",
            "rgb(calc(0px) 0 0)",
            "hsl(calc(50%) 50% 50%)",
            "rgb(calc(1), 50%, 50%)",
            "rgb(calc(1) 0)",
            "rgb(calc(1 0 0)",
            "lab(foo(1) 0 0)",
            "color-mix(in srgb, red calc(150%), blue)",
            "rgb(clamp(10, -none, 20) 0 0)",
            "rgb(clamp(10, none, 20) 0 0)",
            "rgb(clamp(10, 15 + none, 20) 0 0)",
            "rgb(clamp(none + 10, 15, 20) 0 0)",
            "rgb(clamp(none / 10, 15, 20) 0 0)",
            "rgb(clamp(-none, 15, 20) 0 0)",
            "rgb(clamp(10, abs(none), 20) 0 0)",
            "rgb(clamp(10, 15, abs(none)) 0 0)",
            "rgb(clamp(10, progress(none, none, none), 20) 0 0)",
        ] {
            assert_eq!(col(bad), None, "{bad}");
        }
    }

    #[test]
    fn color_mix_srgb() {
        near("color-mix(in srgb, red 50%, blue)", [128, 0, 128, 255], 0);
        near("color-mix(in srgb, red, blue)", [128, 0, 128, 255], 0);
        near("color-mix(in srgb, red, blue 25%)", [191, 0, 64, 255], 0);
        near("color-mix(in srgb, 25% red, blue)", [64, 0, 191, 255], 0);
        near("color-mix(in srgb, red 100%, blue 0%)", [255, 0, 0, 255], 0);
        // Percentages summing to 100 or more are scaled; below 100 scale the alpha.
        near(
            "color-mix(in srgb, red 80%, blue 80%)",
            [128, 0, 128, 255],
            0,
        );
        near(
            "color-mix(in srgb, red 25%, blue 25%)",
            [128, 0, 128, 128],
            0,
        );
        near(
            "color-mix(in srgb, red 10%, blue 10%)",
            [128, 0, 128, 51],
            0,
        );
        near(
            "color-mix(in srgb-linear, red, blue)",
            [188, 0, 188, 255],
            1,
        );
        near("color-mix(in srgb, white, black)", [128, 128, 128, 255], 0);
        near("COLOR-MIX(IN SRGB, RED, BLUE)", [128, 0, 128, 255], 0);
    }

    #[test]
    fn color_mix_alpha_is_premultiplied() {
        // Mixing with transparent keeps the colour and halves the alpha.
        near("color-mix(in srgb, red, transparent)", [255, 0, 0, 128], 0);
        near(
            "color-mix(in srgb, transparent, red 25%)",
            [255, 0, 0, 64],
            0,
        );
        near(
            "color-mix(in oklab, blue, transparent)",
            [0, 0, 255, 128],
            1,
        );
        near(
            "color-mix(in srgb, rgb(255 0 0 / 50%), rgb(0 0 255 / 100%))",
            [85, 0, 170, 191],
            1,
        );
        near(
            "color-mix(in srgb, transparent, transparent)",
            [0, 0, 0, 0],
            0,
        );
    }

    #[test]
    fn color_mix_other_spaces() {
        near(
            "color-mix(in oklab, red 100%, blue 0%)",
            [255, 0, 0, 255],
            1,
        );
        near("color-mix(in lab, white, black)", [119, 119, 119, 255], 2);
        near("color-mix(in oklab, white, black)", [99, 99, 99, 255], 2);
        near("color-mix(in lch, red 0%, blue)", [0, 0, 255, 255], 2);
        near("color-mix(in hsl, red, lime)", [255, 255, 0, 255], 1);
        near("color-mix(in hwb, red, lime)", [255, 255, 0, 255], 1);
        // Hue interpolation: red (0) and blue (240): shorter goes through magenta, longer
        // through green.
        let sh = col("color-mix(in hsl, red, blue)").unwrap();
        assert!(sh[0] > 100 && sh[1] == 0 && sh[2] > 100, "{sh:?}");
        let lg = col("color-mix(in hsl longer hue, red, blue)").unwrap();
        assert!(lg[1] > 100 && lg[0] < 150 && lg[2] < 150, "{lg:?}");
        assert_eq!(
            col("color-mix(in hsl shorter hue, red, blue)"),
            col("color-mix(in hsl, red, blue)")
        );
        // increasing: 0 -> 240 directly, through green; decreasing: through magenta.
        assert_eq!(
            col("color-mix(in oklch increasing hue, red, blue)"),
            col("color-mix(in oklch longer hue, red, blue)")
        );
        assert_eq!(
            col("color-mix(in oklch decreasing hue, red, blue)"),
            col("color-mix(in oklch shorter hue, red, blue)")
        );
        // A gray has no hue and takes the other colour's.
        let w = col("color-mix(in oklch, white, red)").unwrap();
        assert!(
            w[0] == 255 && w[1] > 100 && w[1] < 200 && w[2] < 200,
            "{w:?}"
        );
        // none carries over in the mixing space.
        near(
            "color-mix(in lab, lab(none 0 0), lab(40% 0 0))",
            [95, 95, 95, 255],
            3,
        );
        // Nested and with functional operands.
        near(
            "color-mix(in srgb, color-mix(in srgb, red, blue), color-mix(in srgb, red, blue))",
            [128, 0, 128, 255],
            0,
        );
        near(
            "color-mix(in srgb, hwb(120 0% 0%), lab(0 0 0))",
            [0, 128, 0, 255],
            1,
        );
        near(
            "color-mix(in srgb, #f00, hsl(240 100% 50%) 50%)",
            [128, 0, 128, 255],
            0,
        );
    }

    #[test]
    fn color_mix_invalid() {
        for bad in [
            "color-mix(in srgb, currentcolor, blue)",
            "color-mix(in srgb, red, CurrentColor 30%)",
            "color-mix(in srgb, red)",
            "color-mix(in srgb, red, blue, green)",
            "color-mix(srgb, red, blue)",
            "color-mix(in, red, blue)",
            "color-mix(in display-p3 longer hue, red, blue)",
            "color-mix(in xyz-d99, red, blue)",
            "color-mix(in srgb longer hue, red, blue)",
            "color-mix(in hsl longer, red, blue)",
            "color-mix(in hsl sideways hue, red, blue)",
            "color-mix(in srgb, red 50% 50%, blue)",
            "color-mix(in srgb, 50% red 50%, blue)",
            "color-mix(in srgb, red 0%, blue 0%)",
            "color-mix(in srgb, red 101%, blue)",
            "color-mix(in srgb, red -5%, blue)",
            "color-mix(in srgb, red 50, blue)",
            "color-mix(in srgb, notacolor, blue)",
            "color-mix(in srgb red, blue)",
            "color-mix(in srgb, color(from currentcolor srgb r g b), blue)",
            "color-mix(in srgb, oklab(from currentcolor l a b), blue)",
            "color-mix(in srgb, lab(50%, 0, 0), blue)",
            "color-mix(in srgb,, red, blue)",
            "color-mix()",
        ] {
            assert_eq!(col(bad), None, "{bad}");
        }
    }

    #[test]
    fn color_mix_nesting_is_capped() {
        let mut s = String::from("red");
        for _ in 0..8 {
            s = format!("color-mix(in srgb, {s}, blue)");
        }
        assert!(col(&s).is_some());
        let s = format!("color-mix(in srgb, {s}, blue)");
        assert_eq!(col(&s), None);
        // Hostile input: very deep nesting neither panics nor overflows the stack.
        let deep = "color-mix(in srgb, ".repeat(5000);
        assert_eq!(col(&deep), None);
        let deep = format!(
            "{}red{}",
            "color-mix(in srgb, ".repeat(5000),
            ", blue)".repeat(5000)
        );
        assert_eq!(col(&deep), None);
    }

    #[test]
    fn extreme_numbers_do_not_panic() {
        for s in [
            "lab(1e308 1e308 1e308)",
            "oklch(1e308 1e308 1e308deg)",
            "hwb(1e308 1e308% 1e308%)",
            "lab(-1e308 -1e308 -1e308)",
            "color-mix(in lab, lab(1e308 1e308 -1e308), oklch(1 1e308 1e308))",
            "color-mix(in hsl longer hue, hwb(1e308turn 0% 0%), red)",
            "oklab(1e999 0 0)",
        ] {
            let _ = col(s);
        }
    }
}
