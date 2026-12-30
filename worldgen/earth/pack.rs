//! The coder of measured ground: a wavelet in whole numbers, whose steps follow how well each place is known, and rANS over whole bands, so that 32 details are
//! read at once. A square of 256 samples goes from coarse to fine, so whoever wants a coarser level stops earlier.
//!
//! Radar errs by metres. A loss as large as that does not add to its noise but takes part of it away, so what comes back lies as near to surveys as what went in.
use crate::worldgen::tile::{lift, midpoint};
use crate::catalog::coder::{Lanes, Tables, signed};

/// Samples to a side of a square: a tile of level 11, or a patch at level 8.
pub const T: usize = 256;
/// Whole numbers to a metre.
pub const UNIT: i32 = 64;
/// Doublings from 8 samples in a patch to 2048.
const LEVELS: usize = 8;
/// Classes of what a detail is guessed to measure, and of the slope, both against its step.
const FINE: usize = 24;
const WIDE: usize = 10;

/// Half octaves of a whole number, by the bits of a float.
#[inline(always)] fn half(v: i32) -> i32 { (((v + 1) as f32).to_bits() as i32 >> 22) - (127 << 1) }
// The wavelet: what lies between two samples less the cubic through four, and the samples with a quarter of what lies beside them. Edges mirror.

#[inline(always)] fn cubic(c: i32, a: i32, b: i32, d: i32) -> i32 { midpoint(c, a, b, d) }
/// How much details may lift a level coarser: a sixteenth of the cell from which they come, `l` levels above the finest.
#[inline(always)] fn most(l: usize) -> i32 { (64 * UNIT / 16) << l }

/// A row of a level with room to mirror it at its ends.
type Row = [i32; T / 2 + 3];
/// The four parts of a level, `n` samples to a side, become the level twice as fine. `most` is what details may lift.
fn merge(low: &[i32], parts: &[Vec<i32>; 3], n: usize, most: i32, out: &mut Vec<i32>) {
    out.resize(4 * n * n, 0);
    // Joins the halves of a row.
    let join = |left: &[i32], d: &[i32], out: &mut [i32]| {
        let (l, d) = (&left[..n], &d[..n]);
        let mut s: Row = [0; T / 2 + 3];  // One before and two after.
        s[1] = l[0] - lift(d[0], d[0], most);
        for ((s, l), d) in s[2..n + 1].iter_mut().zip(&l[1..]).zip(d.windows(2)) { *s = l - lift(d[0], d[1], most) }
        (s[0], s[n + 1], s[n + 2]) = (s[2], s[n], s[n - 1]);
        for ((t, d), q) in out.chunks_exact_mut(2).zip(d).zip(s.windows(4)) { t[0] = q[1]; t[1] = d + cubic(q[0], q[1], q[2], q[3]) }
    };
    // Of both halves the last four even rows, each by its number.
    let halves = [(low, &parts[1][..]), (&parts[0][..], &parts[2][..])];
    let (mut even, mut there) = ([[[0i32; T / 2]; 4]; 2], 0);
    for (j, out) in out.chunks_exact_mut(4 * n).enumerate() {
        while there < n.min(j + 3) {
            for ((s, d), even) in halves.iter().zip(&mut even) {
                let (a, b) = (&d[there.saturating_sub(1) * n..][..n], &d[there * n..][..n]);
                for (((t, s), a), b) in even[there % 4][..n].iter_mut().zip(&s[there * n..][..n]).zip(a).zip(b) { *t = s - lift(*a, *b, most) }
            }
            there += 1;
        }
        let (first, second) = out.split_at_mut(2 * n);
        join(&even[0][j % 4], &even[1][j % 4], first);
        let mut odd = [[0i32; T / 2]; 2];
        for (((_, d), even), odd) in halves.iter().zip(&even).zip(&mut odd) {
            let at = |k: isize| &even[(if k < 0 { -k } else if k >= n as isize { 2 * n as isize - 1 - k } else { k }) as usize % 4][..n];
            let k = j as isize;
            for (((((t, d), c), a), b), e) in odd[..n].iter_mut().zip(&d[j * n..][..n]).zip(at(k - 1)).zip(at(k)).zip(at(k + 1)).zip(at(k + 2)) { *t = d + cubic(*c, *a, *b, *e) }
        }
        join(&odd[0], &odd[1], second);
    }
}

/// Twice the logarithm of 0.1 m and 0.35 spread^0.6, near enough: what steep ground adds to the noise of its block.
#[inline(always)] fn slope(spread: i32) -> i32 { ((half(spread) * 72 + 64 >> 7) - 9).max(-4) }

/// The entries of a table that some numbers name.
#[cfg(target_feature = "avx512f")]
fn looked(table: &[i32; 128], at: &[i32], out: &mut [i32]) {
    use std::arch::x86_64::*;
    // In registers, for to gather sixteen from memory takes longer than all else that is done with them.
    let t: [__m512i; 8] = std::array::from_fn(|k| unsafe { _mm512_loadu_si512(table[16 * k..][..16].as_ptr().cast()) });
    for (at, out) in at.as_chunks::<16>().0.iter().zip(out.as_chunks_mut::<16>().0) { unsafe {
        let k = _mm512_loadu_si512(at.as_ptr().cast());
        let pair = |q: usize| _mm512_permutex2var_epi32(t[q], k, t[q + 1]);
        let (a, b, c, d) = (pair(0), pair(2), pair(4), pair(6));
        let (odd, high) = (_mm512_test_epi32_mask(k, _mm512_set1_epi32(32)), _mm512_test_epi32_mask(k, _mm512_set1_epi32(64)));
        _mm512_storeu_si512(out.as_mut_ptr().cast(), _mm512_mask_blend_epi32(high, _mm512_mask_blend_epi32(odd, a, b), _mm512_mask_blend_epi32(odd, c, d)));
    } }
}
#[cfg(not(target_feature = "avx512f"))]
fn looked(table: &[i32; 128], at: &[i32], out: &mut [i32]) { for (o, &k) in out.iter_mut().zip(at) { *o = table[k as usize & 127] } }

/// Room that a hand keeps from one square to the next.
#[derive(Default)] pub struct Room { a: [Vec<i32>; 4], parts: [Vec<i32>; 3], out: Vec<i32> }

/// Goes over a square from coarse to fine, from `n` samples to a side `until` so many. `top` tells how many levels are finer than its finest. `read` is given
/// a part and the pair of classes of each of its details, and puts in how many steps they measure.
fn walk(
    first: Vec<i32>, mut n: usize, until: usize, top: usize, noise: &[i32], steps: &[[i32; 128]], room: &mut Room, mut read: impl FnMut(usize, &[u8], &mut [i32]),
) -> Vec<i32> {
    let mut low = first;
    let Room { a: [rough, wide, known, sizes], parts, out } = room;
    rough.clear(); rough.resize(n * n, 0);
    while n < until {
        let (m, cell, l) = (n * n, T / n, (T / n).trailing_zeros() as usize - 1 + top);
        for v in [&mut *wide, known, sizes].into_iter().chain(&mut *parts) { v.resize(m, 0) }
        for j in 0..n {
            // How far the samples about each place lie apart, and how well it is known.
            let (a, b, w) = (&low[j * n..][..n], &low[(j + 1).min(n - 1) * n..][..n], &mut wide[j * n..][..n]);
            for (((w, a), b), (c, d)) in w.iter_mut().zip(a).zip(b).zip(a[1..].iter().zip(&b[1..])) { *w = a.max(c).max(b.max(d)) - a.min(c).min(b.min(d)) }
            w[n - 1] = w[n - 2];
            let (blocks, q) = (&noise[j * cell / 16 * 16..][..16], &mut known[j * n..][..n]);
            if cell <= 16 { for (c, q) in q.chunks_exact_mut(16 / cell).enumerate() { q.fill(blocks[c]) } } else {
                for (i, q) in q.iter_mut().enumerate() { *q = blocks[i * cell / 16] }
            }
            for (q, w) in q.iter_mut().zip(w) { *q = (*q + slope(*w >> (l + 1)) + 32).max(0).min(127) }
        }
        // Row by row, or as many as make a whole vector, so that all that is only asked for once stays at hand.
        let some = n.max(T / 2 / 4);
        // Besides, the sizes of the row before as they were, and the mean about each place of a row.
        let (mut step, mut guess, mut pair, mut many, mut before, mut told) = ([0i32; T / 2], [0i32; T / 2], [0u8; T / 2], [0i32; T / 2], [0i32; T / 2], [0i32; T / 2]);
        let (step, guess, pair, many) = (&mut step[..some], &mut guess[..some], &mut pair[..some], &mut many[..some]);
        for b in 0..3 {
            let table = &steps[l * 3 + b];
            before[..n].copy_from_slice(&sizes[..n]);
            for from in (0..m).step_by(some) {
                looked(table, &known[from..][..some], step);
                // What a detail may measure: as those of the level before, and of the parts of this one that are known.
                guess.copy_from_slice(&rough[from..][..some]);
                if b > 0 { for (k, guess) in guess.chunks_exact_mut(n).enumerate() {
                    let j = from / n + k;
                    about(if k > 0 { &sizes[(j - 1) * n..] } else { &before }, &sizes[j * n..], &sizes[(j + 1).min(n - 1) * n..], &mut told[..n], [256, 128][b - 1]);
                    for (g, t) in guess.iter_mut().zip(&told) { *g = *g + 3 * t >> 2 }
                } }
                for (((p, &g), &w), &s) in pair.iter_mut().zip(&*guess).zip(&wide[from..]).zip(&*step) {
                    let s = half(s);
                    *p = ((half(g) - s + 10).max(0).min(FINE as i32 - 1) * WIDE as i32 + (half(w) - s + 1 >> 1).max(0).min(WIDE as i32 - 1)) as u8;
                }
                read(l * 3 + b, pair, many);
                let (part, sizes) = (&mut parts[b][from..][..some], &mut sizes[from..][..some]);
                before[..n].copy_from_slice(&sizes[some - n..]);
                // A tenth of a step nearer to none, for small details are many.
                for ((p, &q), &s) in part.iter_mut().zip(&*many).zip(&*step) {
                    let less = s * 26 >> 8;
                    *p = q * s - if q > 0 { less } else if q < 0 { -less } else { 0 }
                }
                if b == 0 { for (o, p) in sizes.iter_mut().zip(part) { *o = p.abs() } } else { for (o, p) in sizes.iter_mut().zip(part) { *o += p.abs() } }
            }
        }
        merge(&low, parts, n, most(l), out);
        std::mem::swap(&mut low, out);
        if 2 * n < until {
            rough.resize(4 * m, 0);
            for (j, to) in rough.chunks_exact_mut(4 * n).enumerate() {
                about(&sizes[j.saturating_sub(1) * n..], &sizes[j * n..], &sizes[(j + 1).min(n - 1) * n..], &mut told[..n], 85);
                let (a, b) = to.split_at_mut(2 * n);
                for (t, v) in a.chunks_exact_mut(2).zip(&told) { t.fill(v >> 1) }
                b.copy_from_slice(a)
            }
        }
        n *= 2;
    }
    low.truncate(until * until);
    low
}
/// The mean about each place of a row, from that and the ones before and after it, as many 256ths of it.
fn about(x: &[i32], y: &[i32], z: &[i32], out: &mut [i32], share: i32) {
    let n = out.len();
    let row = |k: usize| x[k] + 2 * y[k] + z[k];
    let ((x, y, z), (first, last)) = ((&x[..n], &y[..n], &z[..n]), (row(0), row(n - 1)));
    let mean = |l: i32, c: i32, r: i32| (l + 2 * c + r >> 4) * share >> 8;
    for ((o, x), (y, z)) in out[1..n - 1].iter_mut().zip(x.windows(3)).zip(y.windows(3).zip(z.windows(3))) {
        let row = |k: usize| x[k] + 2 * y[k] + z[k];
        *o = mean(row(0), row(1), row(2))
    }
    (out[0], out[n - 1]) = (mean(first, first, row(1)), mean(row(n - 2), last, last));
}

/// The contexts of details are by part and pair of classes, 256 to a part, and that of the noise follows them.
const NOISE: usize = 3 * LEVELS;
/// The block to the west, or south of the first ones.
#[inline(always)] fn before(noise: &[i32], k: usize) -> i32 { if k % 16 != 0 { noise[k - 1] } else if k > 0 { noise[k - 16] } else { 0 } }

/// The steps of each part by quarter octaves of how well a place is known, and the tables.
pub struct Coder { steps: Vec<[i32; 128]>, tables: Tables }
impl Coder {
    /// From a head, and what follows it.
    pub fn open(head: &[u8]) -> (Coder, &[u8]) {
        let (steps, rest) = head.split_at(3 * LEVELS * size_of::<[i32; 128]>());
        let (tables, rest) = Tables::open(rest);
        (Coder { steps: steps.as_chunks::<512>().0.iter().map(|s| std::array::from_fn(|q| i32::from_le_bytes(s[4 * q..4 * q + 4].try_into().unwrap()))).collect(), tables }, rest)
    }

    /// A square from its record, `until` so many samples to a side.
    pub fn square(&self, raw: &[u8], first: Vec<i32>, start: usize, until: usize, top: usize, room: &mut Room) -> Vec<i32> {
        let mut lanes = Lanes::new(&self.tables, raw);
        let mut read = |part: usize, pair: &[u8], out: &mut [i32]| { lanes.read(256 * part, pair, out); for o in out { *o = signed(*o as u32) } };
        let mut noise = [0i32; 256];
        read(NOISE, &[0; 256], &mut noise);
        for k in 1..256 { noise[k] += before(&noise, k) }
        walk(first, start, until, top, &noise, &self.steps, room, read)
    }
}
