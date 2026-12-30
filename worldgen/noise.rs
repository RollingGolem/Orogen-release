//! Deterministic lattice noise and fixed-order floating-point approximations.
use crate::catalog::{rng, simd::W};
use std::f32::consts::TAU;

const SEED: u64 = 0x4F52_4F47_454E;

#[inline(always)]
pub fn hash(salt: u64, x: i64, y: i64) -> u64 { rng::mix(rng::mix(rng::mix(SEED ^ salt).wrapping_add(x as u64)).wrapping_add(y as u64)) }

#[inline(always)]
pub fn ramp(value: f32, low: f32, high: f32) -> f32 { ((value - low) / (high - low)).clamp(0.0, 1.0) }

/// A whole number under 2^51 as an integer, read off the mantissa of a larger float. Loops over it vectorise.
#[inline(always)]
pub fn whole(x: f64) -> usize { (x + 6_755_399_441_055_744.0).to_bits().wrapping_sub(0x4338_0000_0000_0000) as usize }

/// How far a number lies above the whole one below it.
#[inline(always)]
pub fn over(x: f64) -> f64 { x - x.floor() }

/// Two independent fractions from one hash.
#[inline(always)]
pub fn unit2(bits: u64) -> [f32; 2] { [rng::unit(bits), rng::unit(bits << 24)] }

#[inline(always)]
pub fn smoothstep(t: f32) -> f32 { t * t * (3.0 - 2.0 * t) }
#[inline(always)]
pub fn smoothstep64(t: f64) -> f64 { t * t * (3.0 - 2.0 * t) }

/// Between the samples of a cell: `a` and `b` along the first row, then `c` and `d` along the next.
#[inline(always)]
pub fn bilerp(a: f32, b: f32, c: f32, d: f32, u: f32, v: f32) -> f32 {
    // Keep the subtractions separate to preserve rounding.
    let offset = (b - a) * u;
    a + offset + (c + (d - c) * u - a - offset) * v
}
/// `bilerp` in eight lanes.
#[inline(always)]
pub fn bilerps(c: [W; 4], u: W, v: W) -> W {
    let offset = (c[1] - c[0]) * u;
    c[0] + offset + (c[2] + (c[3] - c[2]) * u - c[0] - offset) * v
}

/// Four samples of each of some cells, whose south-west corners are given.
#[inline(always)]
fn corners<const K: usize>(salt: u64, column: [usize; K], row: [usize; K]) -> [[f32; K]; 4] {
    let seed = rng::mix(SEED ^ salt);
    let mut out = [[0.0; K]; 4];
    for (c, out) in out.iter_mut().enumerate() {
        for k in 0..K {
            let side = rng::mix(seed.wrapping_add(column[k] as u64).wrapping_add(c as u64 & 1));
            out[k] = rng::unit(rng::mix(side.wrapping_add(row[k] as u64).wrapping_add(c as u64 >> 1)));
        }
    }
    out
}

/// Lattice noise at the eight points that `at` gives.
#[inline(always)]
pub fn each(salt: u64, at: impl Fn(usize) -> [f64; 2]) -> W {
    let (mut column, mut row, mut u, mut v) = ([0; 8], [0; 8], [0.0; 8], [0.0; 8]);
    for k in 0..8 {
        let [x, y] = at(k);
        let (left, bottom) = (x.floor(), y.floor());
        (column[k], row[k]) = (whole(left), whole(bottom));
        (u[k], v[k]) = (smoothstep64(x - left) as f32, smoothstep64(y - bottom) as f32);
    }
    let alike = column == [column[0]; 8] && row == [row[0]; 8];
    let c = if alike { corners(salt, [column[0]], [row[0]]).map(|c| W::all(c[0])) } else { corners(salt, column, row).map(W::of) };
    bilerps(c, W::of(u), W::of(v))
}

pub fn value(salt: u64, x: f64, y: f64) -> f32 {
    let (left, bottom) = (x.floor(), y.floor());
    let [[a], [b], [c], [d]] = corners(salt, [whole(left)], [whole(bottom)]);
    bilerp(a, b, c, d, smoothstep64(x - left) as f32, smoothstep64(y - bottom) as f32)
}

/// Sine on [-π/2, π/2].
#[inline(always)]
pub const fn sine(x: f32) -> f32 {
    let x2 = x * x;
    let tail = 1.0 / 120.0 - x2 * (1.0 / 5040.0 - x2 * (1.0 / 362880.0 - x2 / 39916800.0));
    x * (1.0 - x2 * (1.0 / 6.0 - x2 * tail))
}
#[inline(always)]
pub fn cosine(turns: f32) -> f32 { sine((0.25 - (turns - turns.round()).abs()) * TAU) }
