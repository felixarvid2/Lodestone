//! Film grain synthesis (specification section 7.18.3), added to the finished picture.

use crate::headers::{FilmGrain, SequenceHeader};
use crate::tables::GAUSSIAN_SEQUENCE;
use crate::{Picture, Plane};

struct Random(u16);

impl Random {
    fn next(&mut self, bits: u32) -> u32 {
        let r = self.0;
        let bit = (r ^ (r >> 1) ^ (r >> 3) ^ (r >> 12)) & 1;
        self.0 = (r >> 1) | (bit << 15);
        (u32::from(self.0) >> (16 - bits)) & ((1 << bits) - 1)
    }
}

const LUMA_W: usize = 82;
const LUMA_H: usize = 73;

fn round2(v: i32, shift: u32) -> i32 {
    if shift == 0 {
        v
    } else {
        (v + (1 << (shift - 1))) >> shift
    }
}

/// One grain template of `w` x `h`.
struct Grain {
    w: usize,
    data: Vec<i32>,
}

fn white_noise(w: usize, h: usize, seed: u16, used: bool, shift: u32) -> Grain {
    let mut random = Random(seed);
    let data = (0..w * h)
        .map(|_| {
            if used {
                round2(
                    i32::from(GAUSSIAN_SEQUENCE[random.next(11) as usize]),
                    shift,
                )
            } else {
                0
            }
        })
        .collect();
    Grain { w, data }
}

/// The auto-regressive filter; `luma` adds the correlation of chroma with luma.
fn auto_regress(
    grain: &mut Grain,
    h: usize,
    coeffs: &[i32],
    lag: usize,
    shift: u32,
    (min, max): (i32, i32),
    luma: Option<(&Grain, usize, usize)>,
) {
    let w = grain.w;
    let lag = lag as isize;
    for y in 3..h {
        for x in 3..w - 3 {
            let mut sum = 0;
            let mut pos = 0;
            'rows: for dy in -lag..=0 {
                for dx in -lag..=lag {
                    if dy == 0 && dx == 0 {
                        break 'rows;
                    }
                    let at = (y as isize + dy) as usize * w + (x as isize + dx) as usize;
                    sum += grain.data[at] * coeffs[pos];
                    pos += 1;
                }
            }
            if let Some((luma, sx, sy)) = luma {
                let lx = ((x - 3) << sx) + 3;
                let ly = ((y - 3) << sy) + 3;
                let mut v = 0;
                for i in 0..=sy {
                    for j in 0..=sx {
                        v += luma.data[(ly + i) * luma.w + lx + j];
                    }
                }
                sum += round2(v, (sx + sy) as u32) * coeffs[pos];
            }
            let at = y * w + x;
            grain.data[at] = (grain.data[at] + round2(sum, shift)).clamp(min, max);
        }
    }
}

/// The piecewise linear scaling function.
fn scaling_lut(points: &[(u8, u8)]) -> [i32; 256] {
    let mut lut = [0; 256];
    let (Some(&first), Some(&last)) = (points.first(), points.last()) else {
        return lut;
    };
    lut[..usize::from(first.0)].fill(i32::from(first.1));
    for pair in points.windows(2) {
        let (x0, y0) = (usize::from(pair[0].0), i32::from(pair[0].1));
        let dx = i32::from(pair[1].0) - i32::from(pair[0].0);
        if dx <= 0 {
            continue;
        }
        let delta = i64::from(i32::from(pair[1].1) - y0) * i64::from((65536 + (dx >> 1)) / dx);
        for x in 0..dx {
            lut[x0 + x as usize] = y0 + ((i64::from(x) * delta + 32768) >> 16) as i32;
        }
    }
    lut[usize::from(last.0)..].fill(i32::from(last.1));
    lut
}

fn scale(lut: &[i32; 256], value: i32, bit_depth: u32) -> i32 {
    let shift = bit_depth - 8;
    let x = (value >> shift).clamp(0, 255) as usize;
    let rem = value - ((x as i32) << shift);
    if bit_depth == 8 || x == 255 {
        lut[x]
    } else {
        lut[x] + round2((lut[x + 1] - lut[x]) * rem, shift)
    }
}

/// The noise of a whole plane: 32x32 luma blocks cut from the template at random places.
struct Noise {
    width: usize,
    data: Vec<i32>,
}

pub(crate) fn apply(picture: &mut Picture, seq: &SequenceHeader, film: &FilmGrain) {
    let bit_depth = picture.bit_depth;
    let w = picture.width as usize;
    let h = picture.height as usize;
    let planes = if picture.mono { 1 } else { 3 };
    let sx = usize::from(seq.color.subsampling_x != 0);
    let sy = usize::from(seq.color.subsampling_y != 0);
    let center = 128i32 << (bit_depth - 8);
    let range = (-center, (256 << (bit_depth - 8)) - 1 - center);
    let gauss_shift = 12 - bit_depth + film.grain_scale_shift;
    let lag = film.ar_coeff_lag;
    let ar_shift = film.ar_coeff_shift;

    let mut luma = white_noise(
        LUMA_W,
        LUMA_H,
        film.seed,
        film.num_y_points > 0,
        gauss_shift,
    );
    if film.num_y_points > 0 {
        auto_regress(
            &mut luma,
            LUMA_H,
            &film.ar_coeffs_y,
            lag,
            ar_shift,
            range,
            None,
        );
    }
    let chroma_w = if sx != 0 { 44 } else { LUMA_W };
    let chroma_h = if sy != 0 { 38 } else { LUMA_H };
    let num_points = [film.num_y_points, film.num_cb_points, film.num_cr_points];
    let used = |plane: usize| num_points[plane] > 0 || (plane > 0 && film.chroma_scaling_from_luma);
    let mut grains = vec![luma];
    for plane in 1..planes {
        let seed = film.seed ^ if plane == 1 { 0xb524 } else { 0x49d8 };
        let mut grain = white_noise(chroma_w, chroma_h, seed, used(plane), gauss_shift);
        if used(plane) {
            let coeffs: &[i32] = if plane == 1 {
                &film.ar_coeffs_cb
            } else {
                &film.ar_coeffs_cr
            };
            let luma = (film.num_y_points > 0).then_some((&grains[0], sx, sy));
            auto_regress(&mut grain, chroma_h, coeffs, lag, ar_shift, range, luma);
        }
        grains.push(grain);
    }

    let lut = |plane: usize| {
        let n = if film.chroma_scaling_from_luma {
            0
        } else {
            plane
        };
        let points: &[(u8, u8)] = match n {
            0 => &film.y_points[..film.num_y_points],
            1 => &film.cb_points[..film.num_cb_points],
            _ => &film.cr_points[..film.num_cr_points],
        };
        scaling_lut(points)
    };

    let noise = noise_images(&grains, film, (w, h), (sx, sy), range);

    let (min_value, max_luma, max_chroma) = if film.clip_to_restricted_range {
        let shift = bit_depth - 8;
        let max_luma = 235 << shift;
        let max_chroma = if seq.color.matrix_coefficients == 0 {
            max_luma
        } else {
            240 << shift
        };
        (16 << shift, max_luma, max_chroma)
    } else {
        let max = (256 << (bit_depth - 8)) - 1;
        (0, max, max)
    };
    let scaling_shift = film.scaling_shift;
    let (y_plane, chroma) = picture.planes.split_at_mut(1);
    let y_plane: &mut Plane = &mut y_plane[0];
    let max = (1 << bit_depth) - 1;
    // Chroma first: it is scaled by the luma samples without noise.
    for plane in 1..planes {
        if !used(plane) {
            continue;
        }
        let lut = lut(plane);
        let out = &mut chroma[plane - 1];
        let (mult, luma_mult, offset) = if plane == 1 {
            (film.cb_mult, film.cb_luma_mult, film.cb_offset)
        } else {
            (film.cr_mult, film.cr_luma_mult, film.cr_offset)
        };
        for y in 0..(h + sy) >> sy {
            let luma_row = &y_plane.data[(y << sy) * y_plane.stride..][..w];
            let noise_row = &noise[plane].data[y * noise[plane].width..];
            let row = &mut out.data[y * out.stride..][..(w + sx) >> sx];
            for (x, v) in row.iter_mut().enumerate() {
                let lx = x << sx;
                let average = if sx != 0 {
                    (i32::from(luma_row[lx]) + i32::from(luma_row[(lx + 1).min(w - 1)]) + 1) >> 1
                } else {
                    i32::from(luma_row[lx])
                };
                let orig = i32::from(*v);
                let merged = if film.chroma_scaling_from_luma {
                    average
                } else {
                    let combined = average * (luma_mult - 128) + orig * (mult - 128);
                    ((combined >> 6) + ((offset - 256) << (bit_depth - 8))).clamp(0, max)
                };
                let n = round2(scale(&lut, merged, bit_depth) * noise_row[x], scaling_shift);
                *v = (orig + n).clamp(min_value, max_chroma) as u16;
            }
        }
    }
    if film.num_y_points > 0 {
        let lut = lut(0);
        for y in 0..h {
            let noise_row = &noise[0].data[y * noise[0].width..];
            let row = &mut y_plane.data[y * y_plane.stride..][..w];
            for (v, &n) in row.iter_mut().zip(noise_row) {
                let orig = i32::from(*v);
                let n = round2(scale(&lut, orig, bit_depth) * n, scaling_shift);
                *v = (orig + n).clamp(min_value, max_luma) as u16;
            }
        }
    }
}

/// The noise stripes and their blending, a row of 32 luma lines at a time.
fn noise_images(
    grains: &[Grain],
    film: &FilmGrain,
    (w, h): (usize, usize),
    (sx, sy): (usize, usize),
    (min, max): (i32, i32),
) -> Vec<Noise> {
    let sub = |plane: usize| if plane == 0 { (0, 0) } else { (sx, sy) };
    let mut images: Vec<Noise> = (0..grains.len())
        .map(|plane| {
            let (px, py) = sub(plane);
            let width = (w + px) >> px;
            Noise {
                width,
                data: vec![0; width * ((h + py) >> py)],
            }
        })
        .collect();
    let blend = |old: i32, new: i32, a: i32, b: i32| round2(old * a + new * b, 5).clamp(min, max);
    // The stripe above and the current one.
    let stripe_width = w + 68;
    let mut previous = vec![vec![0i32; stripe_width * 34]; grains.len()];
    let mut stripe = previous.clone();
    for num in 0..h.div_ceil(2).div_ceil(16) {
        let mut random = Random(
            film.seed
                ^ ((((num * 37 + 178) & 255) << 8) as u16)
                ^ (((num * 173 + 105) & 255) as u16),
        );
        for x in (0..w.div_ceil(2)).step_by(16) {
            let rand = random.next(8) as usize;
            let (offset_x, offset_y) = (rand >> 4, rand & 15);
            for (plane, grain) in grains.iter().enumerate() {
                let (px, py) = sub(plane);
                let gx = if px != 0 {
                    6 + offset_x
                } else {
                    9 + offset_x * 2
                };
                let gy = if py != 0 {
                    6 + offset_y
                } else {
                    9 + offset_y * 2
                };
                let at = if px != 0 { x } else { x * 2 };
                for i in 0..34 >> py {
                    let from = &grain.data[(gy + i) * grain.w + gx..][..34 >> px];
                    let to = &mut stripe[plane][i * stripe_width + at..][..34 >> px];
                    let mut skip = 0;
                    if film.overlap && x > 0 {
                        if px == 0 {
                            to[0] = blend(to[0], from[0], 27, 17);
                            to[1] = blend(to[1], from[1], 17, 27);
                            skip = 2;
                        } else {
                            to[0] = blend(to[0], from[0], 23, 22);
                            skip = 1;
                        }
                    }
                    to[skip..].copy_from_slice(&from[skip..]);
                }
            }
        }
        for (plane, image) in images.iter_mut().enumerate() {
            let (_, py) = sub(plane);
            let rows = 32 >> py;
            let height = image.data.len() / image.width;
            for i in 0..rows {
                let y = num * rows + i;
                if y >= height {
                    break;
                }
                let from = &stripe[plane][i * stripe_width..][..image.width];
                let to = &mut image.data[y * image.width..][..image.width];
                to.copy_from_slice(from);
                let weights = match (py, i) {
                    (0, 0) => Some((27, 17)),
                    (0, 1) => Some((17, 27)),
                    (1, 0) => Some((23, 22)),
                    _ => None,
                };
                if let Some((a, b)) = weights
                    && num > 0
                    && film.overlap
                {
                    let old = &previous[plane][(i + rows) * stripe_width..];
                    for (to, &old) in to.iter_mut().zip(old) {
                        *to = blend(old, *to, a, b);
                    }
                }
            }
        }
        std::mem::swap(&mut previous, &mut stripe);
    }
    images
}
