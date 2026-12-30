//! Deterministic draws, and noise in three dimensions.
use crate::catalog::rng::{self, MIX_A, MIX_B, mix};
use crate::catalog::simd::*;
use super::curve::ramp;
use std::arch::x86_64::_mm256_permutevar8x32_ps;
use std::f32::consts::TAU;

const WEYL_STEP: u64 = 0x9E37_79B9_7F4A_7C15;

pub struct Rng { state: u64 }

pub fn new(seed: u64, variant: usize) -> Rng { Rng { state: mix(seed << 32 | variant as u64) } }

impl Rng {
    #[inline(always)] pub fn next(&mut self) -> u64 { self.state = self.state.wrapping_add(WEYL_STEP); mix(self.state) }
    #[inline(always)] pub fn unit(&mut self) -> f32 { rng::unit(self.next()) }
    #[inline(always)] pub fn range(&mut self, low: f32, high: f32) -> f32 { low + (high - low) * self.unit() }
    #[inline(always)] pub fn signed(&mut self) -> f32 { self.unit() * 2.0 - 1.0 }
    #[inline(always)] pub fn angle(&mut self) -> f32 { self.unit() * TAU }
    /// A whole number from `low` to `high`, both included.
    #[inline(always)] pub fn pick(&mut self, low: usize, high: usize) -> usize { low + self.next() as usize % (high - low + 1) }
    #[inline(always)] pub fn jitter(&mut self) -> V { v3(self.signed(), self.signed(), self.signed()) }
    /// Draws for unrelated noise fields, from one step of the sequence: take one seed after another from it.
    #[inline(always)] pub fn seeds(&mut self) -> Rng { Rng { state: self.next() } }
}

/// The draw at a corner of a lattice.
#[inline(always)]
fn corner(seed: u64, [x, y, z]: [i64; 3]) -> f32 {
    rng::unit(mix(seed.wrapping_add(x as u64).wrapping_mul(WEYL_STEP) ^ (y as u64).wrapping_mul(MIX_A) ^ (z as u64).wrapping_mul(MIX_B)))
}
#[inline]
fn value(seed: u64, point: V) -> f32 {
    let cell = point.floor();
    let offset = point - cell;
    let [u, v, w] = (offset * offset * (V::splat(3.0) - 2.0 * offset)).xyz();
    let [x, y, z] = cell.xyz().map(|c| c as i64);
    let edge = |j, k| ramp([corner(seed, [x, y + j, z + k]), corner(seed, [x + 1, y + j, z + k])], u);
    ramp([ramp([edge(0, 0), edge(1, 0)], v), ramp([edge(0, 1), edge(1, 1)], v)], w) * 2.0 - 1.0
}

/// From one octave to the next.
const FINER: f32 = 2.03;
const AWAY: V = v3(13.7, -7.3, 5.1);

/// Signed fractal noise in [-1, 1].
pub fn noise(seed: u64, at: V, octaves: usize) -> f32 {
    let mut seeds = Rng { state: seed };
    let (mut point, mut sum, mut amplitude, mut weight) = (at, 0.0, 0.5, 0.0);
    for _ in 0..octaves {
        sum += amplitude * value(seeds.next(), point);
        weight += amplitude;
        amplitude *= 0.5;
        point = point * FINER + AWAY;
    }
    sum / weight
}

/// `noise` of scaled points in a box, eight at a time. It has drawn all of its corners: each octave's lowest cell, corners a side and draws.
pub struct Field { scale: V, octaves: Vec<([i32; 3], [i32; 3], Vec<f32>)> }

impl Field {
    pub fn new(seed: u64, (scale, octaves): (V, usize), low: V, high: V) -> Field {
        let (mut seeds, mut low, mut high) = (Rng { state: seed }, low * scale, high * scale);
        let octaves = (0..octaves).map(|_| {
            let seed = seeds.next();
            let from = low.floor().xyz().map(|x| x as i32);
            let [w, d, h] = std::array::from_fn(|axis| high.lane(axis).floor() as i32 + 2 - from[axis]);
            // Eight can be read from the last cell on.
            let draws = (0..w * d * h + 8).map(|i| corner(seed, [from[0] + i % w, from[1] + i / w % d, from[2] + i / w / d].map(i64::from))).collect();
            (low, high) = (low * FINER + AWAY, high * FINER + AWAY);
            (from, [w, d, h], draws)
        }).collect();
        Field { scale, octaves }
    }

    #[inline]
    pub fn at(&self, x: W, y: W, z: W) -> W {
        let mut p = [x * self.scale.x(), y * self.scale.y(), z * self.scale.z()];
        let (mut sum, mut amplitude, mut weight) = (W::ZERO, 0.5, 0.0);
        for (from, size, draws) in &self.octaves {
            let (mut at, mut t) = (I::ZERO, [W::ZERO; 3]);
            for axis in [2, 1, 0] {
                let cell = p[axis].floor();
                let off = p[axis] - cell;
                t[axis] = off * off * (3.0 - 2.0 * off);
                at = at * I::all(size[axis]) + (cell.int() - I::all(from[axis])).max(I::ZERO).min(I::all(size[axis] - 2));
                p[axis] = p[axis] * FINER + AWAY.lane(axis);
            }
            // Neighbours mostly lie in the same row of cells.
            let places = at.array();
            let first = places.into_iter().min().unwrap();
            let ahead = at - I::all(first);
            let together = !ahead.gt(I::all(7)).any();
            let mut c = [W::ZERO; 8];
            for (k, c) in (0..).zip(&mut c) {
                let after = ((k & 1) + (k >> 1 & 1) * size[0] + (k >> 2) * size[0] * size[1]) as usize;
                *c = if !together { W::each(|k| draws[places[k] as usize + after]) } else {
                    unsafe { W(_mm256_permutevar8x32_ps(W::load(&draws[first as usize + after..]).0, ahead.0)) }
                };
            }
            for (axis, t) in t.into_iter().enumerate() { for k in 0..4 >> axis { c[k] = c[2 * k] + (c[2 * k + 1] - c[2 * k]) * t } }
            sum += amplitude * (c[0] * 2.0 - 1.0);
            weight += amplitude;
            amplitude *= 0.5;
        }
        sum / weight
    }
}
