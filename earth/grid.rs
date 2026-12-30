//! What the bake asks of rasters: parts, distances, sums and filters. A raster is a slice of whole rows, `w` wide, the first row in the south.
use crate::catalog::par;
use std::collections::VecDeque;

pub fn high<T>(a: &[T], w: usize) -> usize { a.len() / w }

/// The parts of a mask that hang together, by sides or also by corners: the number of each sample's from 1 on, in the order of their first samples, and how many.
pub fn label(mask: impl Fn(usize) -> bool, w: usize, h: usize, corners: bool) -> (Vec<u32>, usize) {
    let mut out = vec![0u32; w * h];
    let mut up = vec![0u32];
    fn find(up: &mut [u32], mut k: u32) -> u32 { while up[k as usize] != k { let g = up[up[k as usize] as usize]; up[k as usize] = g; k = g } k }
    for j in 0..h { for i in 0..w {
        let a = j * w + i;
        if !mask(a) { continue }
        let mut own = 0;
        let mut meet = |b: usize, out: &[u32], up: &mut Vec<u32>| if out[b] != 0 {
            let r = find(up, out[b]);
            if own == 0 { own = r } else if own != r { let (x, y) = (own.min(r), own.max(r)); up[y as usize] = x; own = x }
        };
        if i > 0 { meet(a - 1, &out, &mut up) }
        if j > 0 {
            meet(a - w, &out, &mut up);
            if corners { if i > 0 { meet(a - w - 1, &out, &mut up) } if i + 1 < w { meet(a - w + 1, &out, &mut up) } }
        }
        if own == 0 { own = up.len() as u32; up.push(own) }
        out[a] = own;
    } }
    let mut name = vec![0u32; up.len()];
    let mut count = 0;
    for a in &mut out { if *a != 0 { let r = find(&mut up, *a) as usize; if name[r] == 0 { count += 1; name[r] = count } *a = name[r] } }
    (out, count as usize)
}
/// How many samples each part has, from 0, which is what lies in none.
pub fn sizes(parts: &[u32], count: usize) -> Vec<u32> { let mut out = vec![0; count + 1]; for &p in parts { out[p as usize] += 1 } out }
/// The box of each part: first column and row, and those past the last.
pub fn boxes(parts: &[u32], w: usize, count: usize) -> Vec<[usize; 4]> {
    let mut out = vec![[usize::MAX, usize::MAX, 0, 0]; count + 1];
    for (a, &p) in parts.iter().enumerate() {
        let (i, j, b) = (a % w, a / w, &mut out[p as usize]);
        *b = [b[0].min(i), b[1].min(j), b[2].max(i + 1), b[3].max(j + 1)]
    }
    out
}

/// Of each sample the squared distance to the nearest that is marked, and that one's number, or `u32::MAX` twice where there is none.
pub fn nearest(marked: impl Fn(usize) -> bool, w: usize, h: usize) -> (Vec<u32>, Vec<u32>) {
    const NONE: u32 = u32::MAX;
    // In its column first, then the lower hull of the parabolas along each row.
    let mut row = vec![NONE; w * h];
    for i in 0..w {
        let mut last = NONE;
        for j in 0..h { if marked(j * w + i) { last = j as u32 } row[j * w + i] = last }
        last = NONE;
        for j in (0..h).rev() {
            let a = j * w + i;
            if marked(a) { last = j as u32 }
            if last != NONE && (row[a] == NONE || last - (j as u32) < j as u32 - row[a]) { row[a] = last }
        }
    }
    let (mut far, mut at) = (vec![NONE; w * h], vec![NONE; w * h]);
    let (mut hull, mut from) = (vec![0usize; w], vec![0f64; w + 1]);
    for j in 0..h {
        let rise = |i: usize| { let r = row[j * w + i]; let d = r as f64 - j as f64; d * d };
        let mut n = 0;
        for i in 0..w {
            if row[j * w + i] == NONE { continue }
            let f = rise(i) + (i * i) as f64;
            while n > 0 {
                let p = hull[n - 1];
                let s = (f - rise(p) - (p * p) as f64) / (2 * (i - p)) as f64;
                if s <= from[n - 1] { n -= 1; continue }
                from[n] = s;
                break;
            }
            if n == 0 { from[0] = f64::MIN }
            hull[n] = i;
            n += 1;
        }
        if n == 0 { continue }
        let mut k = 0;
        for i in 0..w {
            while k + 1 < n && from[k + 1] < i as f64 { k += 1 }
            let p = hull[k];
            let d = i as f64 - p as f64;
            far[j * w + i] = (rise(p) + d * d) as u32;
            at[j * w + i] = row[j * w + i - i + p] * w as u32 + p as u32;
        }
    }
    (far, at)
}
/// Samples to the nearest that is not in the mask, 0 outside it: scipy's `distance_transform_edt`.
pub fn depth(mask: impl Fn(usize) -> bool, w: usize, h: usize) -> Vec<f32> {
    nearest(|a| !mask(a), w, h).0.into_iter().map(|d| if d == u32::MAX { f32::MAX } else { (d as f32).sqrt() }).collect()
}

/// Sums over the squares of `2 r + 1` about each sample, clipped at the edges.
pub fn sums(a: impl Fn(usize) -> f64, w: usize, h: usize, r: usize) -> Vec<f64> {
    let (mut columns, mut out, mut run) = (vec![0f64; w], vec![0f64; w * h], vec![0f64; w + 1]);
    for j in 0..r.min(h) { for (i, c) in columns.iter_mut().enumerate() { *c += a(j * w + i) } }
    for j in 0..h {
        if j + r < h { for (i, c) in columns.iter_mut().enumerate() { *c += a((j + r) * w + i) } }
        if j > r { for (i, c) in columns.iter_mut().enumerate() { *c -= a((j - r - 1) * w + i) } }
        let mut sum = 0.0;
        for (r, c) in run[1..].iter_mut().zip(&columns) { sum += c; *r = sum }
        for (i, o) in out[j * w..][..w].iter_mut().enumerate() { *o = run[(i + r + 1).min(w)] - run[i.saturating_sub(r)] }
    }
    out
}

/// How a filter goes on past an edge: mirrored with the last sample twice, as scipy does by itself, or the last sample on and on.
#[derive(Clone, Copy, PartialEq)] pub enum Past { Mirror, Last }
impl Past {
    #[inline(always)]
    pub fn at(self, k: isize, n: usize) -> usize {
        let m = n as isize;
        match self {
            _ if k >= 0 && k < m => k as usize,
            Past::Last => k.clamp(0, m - 1) as usize,
            Past::Mirror => { let k = k.rem_euclid(2 * m); (if k < m { k } else { 2 * m - 1 - k }) as usize }
        }
    }
}
/// A raster weighed by a kernel of odd length along its rows and one along its columns.
pub fn weighed(a: &[f32], w: usize, along: &[f32], up: &[f32], past: [Past; 2]) -> Vec<f32> {
    let h = high(a, w);
    let mut held = vec![0f32; a.len()];
    let r = along.len() as isize / 2;
    par::chunks(&mut held, w, |j, out| {
        let row: Vec<f32> = (-r..w as isize + r).map(|i| a[j * w + past[0].at(i, w)]).collect();
        for (k, f) in along.iter().enumerate() { for (o, v) in out.iter_mut().zip(&row[k..]) { *o += f * v } }
    });
    let (mut out, r) = (vec![0f32; a.len()], up.len() as isize / 2);
    par::chunks(&mut out, w, |j, out| for (k, f) in up.iter().enumerate() {
        let row = &held[past[1].at(j as isize + k as isize - r, h) * w..][..w];
        for (o, v) in out.iter_mut().zip(row) { *o += f * v }
    });
    out
}
/// The bell of scipy's `gaussian_filter`, cut at four widths.
pub fn bell(wide: f64) -> Vec<f32> {
    let r = (4.0 * wide + 0.5) as i32;
    let all: Vec<f64> = (-r..=r).map(|k| (-0.5 * (k as f64 / wide).powi(2)).exp()).collect();
    let sum: f64 = all.iter().sum();
    all.iter().map(|v| (v / sum) as f32).collect()
}
pub fn blurred(a: &[f32], w: usize, wide: f64, past: [Past; 2]) -> Vec<f32> { let b = bell(wide); weighed(a, w, &b, &b, past) }
/// The means over squares of `n` samples to a side: scipy's `uniform_filter`.
pub fn evened(a: &[f32], w: usize, n: usize, past: [Past; 2]) -> Vec<f32> { let k = vec![1.0 / n as f32; n]; weighed(a, w, &k, &k, past) }

/// The greatest of the samples in the squares of `2 r + 1` about each, or whatever else `best` takes of two, clipped at the edges.
pub fn extreme<T: Copy + Send + Sync>(a: &[T], w: usize, r: usize, best: impl Fn(T, T) -> T + Sync) -> Vec<T> {
    let over = |a: &mut [T], b: &[T]| for (a, b) in a.iter_mut().zip(b) { *a = best(*a, *b) };
    let mut wide = a.to_vec();
    // Each turn doubles how far a sample sees to both sides.
    let turns: Vec<usize> = (0..).scan(0, |far, _| { let by = (*far + 1).min(r - *far); *far += by; (by > 0).then_some(by) }).collect();
    par::chunks(&mut wide, w, |_, row| {
        let (mut ahead, mut held) = (row.to_vec(), row.to_vec());
        for &by in turns.iter().filter(|by| **by < w) {
            held.copy_from_slice(&ahead);
            over(&mut ahead, &held[by..]);
            held.copy_from_slice(row);
            over(&mut row[by..], &held);
        }
        over(row, &ahead)
    });
    let (h, mut out) = (high(a, w), wide.clone());
    par::chunks(&mut out, w, |j, row| for k in (j.saturating_sub(r)..(j + r + 1).min(h)).filter(|k| *k != j) { over(row, &wide[k * w..][..w]) });
    out
}
/// A mask grown by so many samples to all sides, by squares, or by its sides alone, sample by sample.
pub fn grown(m: &[bool], w: usize, r: usize, corners: bool) -> Vec<bool> {
    if corners { return extreme(m, w, r, |a, b| a | b) }
    let (h, mut a) = (high(m, w), m.to_vec());
    for _ in 0..r {
        let b = a.clone();
        for j in 0..h {
            for i in 0..w { let k = j * w + i; a[k] = b[k] || i > 0 && b[k - 1] || i + 1 < w && b[k + 1] || j > 0 && b[k - w] || j + 1 < h && b[k + w] }
        }
    }
    a
}
/// And shrunk: past the edges nothing is in the mask, as in scipy.
pub fn shrunk(m: &[bool], w: usize, r: usize, corners: bool) -> Vec<bool> {
    let h = high(m, w);
    let not: Vec<bool> = m.iter().map(|v| !v).collect();
    let mut out: Vec<bool> = grown(&not, w, r, corners).iter().map(|v| !v).collect();
    for j in 0..h { for i in 0..w { if i < r || j < r || i + r >= w || j + r >= h { out[j * w + i] = false } } }
    out
}
/// The union of all squares of `n` samples to a side that lie in the mask as a whole: scipy's `binary_opening` by a square.
pub fn opened(m: &[bool], w: usize, n: usize) -> Vec<bool> { opened_by(m, w, n, n) }
/// The same with rectangles, so many samples wide and high.
pub fn opened_by(m: &[bool], w: usize, wide: usize, tall: usize) -> Vec<bool> {
    let h = high(m, w);
    let count = sums_from(m, w);
    let mut first = vec![0i32; (w + 1) * (h + 1)];  // Differences that sum up to how many rectangles cover each sample.
    for j in 0..(h + 1).saturating_sub(tall) { for i in 0..(w + 1).saturating_sub(wide) {
        let at = |j: usize, i: usize| count[j * (w + 1) + i];
        if (at(j + tall, i + wide) + at(j, i) - at(j, i + wide) - at(j + tall, i)) as usize == wide * tall {
            first[j * (w + 1) + i] += 1;
            first[j * (w + 1) + i + wide] -= 1;
            first[(j + tall) * (w + 1) + i] -= 1;
            first[(j + tall) * (w + 1) + i + wide] += 1
        }
    } }
    let mut out = vec![false; w * h];
    let mut above = vec![0i32; w + 1];
    for j in 0..h { let mut run = 0; for i in 0..w { run += first[j * (w + 1) + i]; above[i] += run; out[j * w + i] = above[i] > 0 } }
    out
}
/// Of a mask how many lie south and west of each corner between samples, `w + 1` of them to a row.
pub fn sums_from(m: &[bool], w: usize) -> Vec<u32> {
    let h = high(m, w);
    let mut out = vec![0u32; (w + 1) * (h + 1)];
    for j in 0..h { let mut run = 0; for i in 0..w { run += m[j * w + i] as u32; out[(j + 1) * (w + 1) + i + 1] = out[j * (w + 1) + i + 1] + run } }
    out
}
/// Fills what no way by the sides of samples leads out of.
pub fn filled(m: &[bool], w: usize) -> Vec<bool> {
    let h = high(m, w);
    let mut open = vec![false; m.len()];
    let mut todo: VecDeque<usize> = (0..m.len()).filter(|a| (a % w == 0 || a % w == w - 1 || a / w == 0 || a / w == h - 1) && !m[*a]).collect();
    for &a in &todo { open[a] = true }
    while let Some(a) = todo.pop_front() { for b in sides(a, w, h) { if !m[b] && !open[b] { open[b] = true; todo.push_back(b) } } }
    open.iter().map(|o| !o).collect()
}
/// The samples beside one by its sides, and by its corners too.
pub fn sides(a: usize, w: usize, h: usize) -> impl Iterator<Item = usize> {
    let (i, j) = (a % w, a / w);
    [(i > 0).then(|| a - 1), (i + 1 < w).then(|| a + 1), (j > 0).then(|| a - w), (j + 1 < h).then(|| a + w)].into_iter().flatten()
}
pub fn around(a: usize, w: usize, h: usize) -> impl Iterator<Item = usize> {
    let (i, j) = (a % w, a / w);
    (j.saturating_sub(1)..(j + 2).min(h)).flat_map(move |y| (i.saturating_sub(1)..(i + 2).min(w)).map(move |x| y * w + x)).filter(move |&b| b != a)
}

/// The value between four samples, by column and row. Past the edges the last one goes on.
#[inline(always)]
pub fn between(a: &[f32], w: usize, x: f64, y: f64) -> f32 {
    let h = high(a, w);
    let (x, y) = (x.clamp(0.0, (w - 1) as f64), y.clamp(0.0, (h - 1) as f64));
    let (i, j) = ((x as usize).min(w.saturating_sub(2)), (y as usize).min(h.saturating_sub(2)));
    let (u, v) = ((x - i as f64) as f32, (y - j as f64) as f32);
    let k = j * w + i;
    let (e, n) = ((w > 1) as usize, if h > 1 { w } else { 0 });
    (1.0 - v) * ((1.0 - u) * a[k] + u * a[k + e]) + v * ((1.0 - u) * a[k + n] + u * a[k + n + e])
}

/// The number that so many percent of the others do not pass, between two of them, as numpy has it. Changes their order.
pub fn percentile(a: &mut [f32], share: f64) -> f32 {
    if a.is_empty() { return f32::NAN }
    let at = share / 100.0 * (a.len() - 1) as f64;
    let k = at as usize;
    let (_, &mut low, rest) = a.select_nth_unstable_by(k, f32::total_cmp);
    let next = rest.iter().copied().fold(f32::INFINITY, f32::min);
    if rest.is_empty() { low } else { low + (next - low) * (at - k as f64) as f32 }
}
pub fn median(a: &mut [f32]) -> f32 { percentile(a, 50.0) }

/// The place of a latitude and longitude on a ball of radius 1.
pub fn ball(latitude: f64, longitude: f64) -> [f32; 3] {
    let (a, b) = (latitude.to_radians(), longitude.to_radians());
    [(a.cos() * b.cos()) as f32, (a.cos() * b.sin()) as f32, a.sin() as f32]
}

/// The parts of a mask that is mostly empty, by the runs along its rows: where the runs of each row begin in the list, and of each run the first column, the one past the last and the
/// number of its part, from 1 on in the order of their first samples.
pub struct Runs { pub rows: Vec<u32>, pub all: Vec<[u32; 3]>, pub count: usize }
impl Runs {
    /// Of the samples that are `kind`.
    pub fn new(a: &[u8], kind: u8, w: usize, corners: bool) -> Runs {
        fn top(up: &mut [u32], mut k: u32) -> u32 { while up[k as usize] != k { up[k as usize] = up[up[k as usize] as usize]; k = up[k as usize] } k }
        let (mut rows, mut all, mut up, c) = (vec![0u32], Vec::<[u32; 3]>::new(), Vec::<u32>::new(), corners as u32);
        for row in a.chunks_exact(w) {
            let begin = all.len();
            for (k, some) in row.chunks(64).enumerate() {
                if !some.iter().fold(false, |any, &v| any | (v == kind)) { continue }
                for (i, _) in some.iter().enumerate().filter(|(_, v)| **v == kind) {
                    let i = (64 * k + i) as u32;
                    match all[begin..].last_mut() { Some(r) if r[1] == i => r[1] += 1, _ => all.push([i, i + 1, all.len() as u32]) }
                }
            }
            up.extend(begin as u32..all.len() as u32);
            let mut below = rows.iter().nth_back(1).map_or(begin, |&b| b as usize);
            for k in begin..all.len() {
                let [from, to, _] = all[k];
                while below < begin && all[below][1] + c <= from { below += 1 }
                let mut b = below;
                while b < begin && all[b][0] < to + c { let (p, q) = (top(&mut up, k as u32), top(&mut up, b as u32)); up[p.max(q) as usize] = p.min(q); b += 1 }
            }
            rows.push(all.len() as u32);
        }
        let mut count = 0;
        for k in 0..all.len() { let t = top(&mut up, k as u32) as usize; all[k][2] = if t == k { count += 1; count } else { all[t][2] } }
        Runs { rows, all, count: count as usize }
    }
    pub fn row(&self, j: usize) -> &[[u32; 3]] { &self.all[self.rows[j] as usize..self.rows[j + 1] as usize] }
    /// The part that a sample lies in, or 0.
    pub fn at(&self, i: usize, j: usize) -> u32 {
        let r = self.row(j);
        r.get(r.partition_point(|r| r[1] as usize <= i)).filter(|r| r[0] as usize <= i).map_or(0, |r| r[2])
    }
}

/// Bytes of 0 and 1 as bits.
#[inline(always)]
#[cfg(target_feature = "avx512bw")]
fn word(on: &[u8; 64]) -> u64 { use std::arch::x86_64::*; unsafe { let v = _mm512_loadu_si512(on.as_ptr().cast()); _mm512_test_epi8_mask(v, v) } }
#[inline(always)]
#[cfg(not(target_feature = "avx512bw"))]
fn word(on: &[u8; 64]) -> u64 { on.as_chunks::<8>().0.iter().rev().fold(0, |word, v| word << 8 | u64::from_le_bytes(*v).wrapping_mul(0x0102040810204080) >> 56) }

/// What holds between each of 64 samples and another.
#[inline(always)] pub fn each64<T: Copy>(a: &[T], b: &[T], is: impl Fn(T, T) -> bool) -> u64 {
    let (a, b): (&[T; 64], &[T; 64]) = (a.first_chunk().unwrap(), b.first_chunk().unwrap());
    let mut on = [0u8; 64];
    for q in 0..64 { on[q] = is(a[q], b[q]) as u8 }
    word(&on)
}

/// A mask with 64 samples to a word, for windows in which little is marked. Its rows are whole words, so a sample has the same number as in a raster.
#[derive(Clone)] pub struct Bits { pub w: usize, pub h: usize, pub a: Vec<u64> }
impl Bits {
    pub fn new(w: usize, h: usize) -> Bits { assert!(w % 64 == 0); Bits { w, h, a: vec![0; w / 64 * h] } }
    /// The samples of a raster that are something.
    #[inline] pub fn of<T: Copy>(a: &[T], w: usize, is: impl Fn(T) -> bool) -> Bits {
        assert!(w % 64 == 0);
        let word = |some: &[T; 64]| { let mut on = [0u8; 64]; for (o, &v) in on.iter_mut().zip(some) { *o = is(v) as u8 } word(&on) };
        Bits { w, h: high(a, w), a: a.as_chunks().0.iter().map(word).collect() }
    }
    /// Masks of one size word by word.
    #[inline] pub fn mix<const K: usize>(of: [&Bits; K], f: impl Fn([u64; K]) -> u64) -> Bits {
        Bits { w: of[0].w, h: of[0].h, a: (0..of[0].a.len()).map(|k| f(std::array::from_fn(|q| of[q].a[k]))).collect() }
    }
    #[inline(always)] pub fn has(&self, k: usize) -> bool { self.a[k / 64] >> (k % 64) & 1 == 1 }
    #[inline(always)] pub fn set(&mut self, k: usize) { self.a[k / 64] |= 1 << (k % 64) }
    #[inline(always)] pub fn unset(&mut self, k: usize) { self.a[k / 64] &= !(1 << (k % 64)) }
    /// Marks a run of samples of a row.
    pub fn fill(&mut self, j: usize, from: usize, to: usize) {
        let (mut k, end) = (j * self.w + from, j * self.w + to);
        while k < end { let n = (64 - k % 64).min(end - k); self.a[k / 64] |= !0 >> (64 - n) << (k % 64); k += n }
    }
    pub fn any(&self) -> bool { self.a.iter().any(|&v| v != 0) }
    /// The numbers of the samples in it.
    #[inline] pub fn each(&self) -> impl Iterator<Item = usize> + '_ {
        self.a.iter().enumerate().filter(|(_, v)| **v != 0).flat_map(|(k, &v)| {
            let mut v = v;
            std::iter::from_fn(move || (v != 0).then(|| { let i = v.trailing_zeros() as usize; v &= v - 1; 64 * k + i }))
        })
    }
    /// What lies in a part of it: so many samples from each edge on, in whole words.
    pub fn within(&self, rim: usize) -> Bits {
        assert!(rim % 64 == 0);
        let (s, r) = (self.w / 64, rim / 64);
        Bits { w: self.w - 2 * rim, h: self.h - 2 * rim, a: (rim..self.h - rim).flat_map(|j| &self.a[j * s + r..(j + 1) * s - r]).copied().collect() }
    }
    /// All within so many samples to the sides and up and down.
    pub fn grown(&self, r: usize) -> Bits { self.grown_by(r, r) }
    /// The same with so many to the sides, and so many up and down.
    pub fn grown_by(&self, along: usize, up: usize) -> Bits {
        let (s, h, mut a) = (self.w / 64, self.h, self.a.clone());
        // Each turn doubles how far it reaches, first along the rows and then across them.
        for row in a.chunks_exact_mut(s) {
            if row.iter().all(|&v| v == 0) { continue }
            let (mut east, mut west, mut far) = (row.to_vec(), row.to_vec(), 1);
            while far <= along {
                let by = far.min(along + 1 - far);
                let (q, b) = (by / 64, by % 64);
                for k in (q..s).rev() { east[k] |= east[k - q] << b | if b > 0 && k > q { east[k - q - 1] >> (64 - b) } else { 0 } }
                for k in 0..s.saturating_sub(q) { west[k] |= west[k + q] >> b | if b > 0 && k + q + 1 < s { west[k + q + 1] << (64 - b) } else { 0 } }
                far += by;
            }
            for (k, v) in row.iter_mut().enumerate() { *v = east[k] | west[k] }
        }
        let (mut north, mut far) = (a.clone(), 1);
        while far <= up {
            let by = far.min(up + 1 - far).min(h);
            for j in (by..h).rev() { let (from, to) = north.split_at_mut(j * s); for (t, f) in to[..s].iter_mut().zip(&from[(j - by) * s..]) { *t |= f } }
            for j in 0..h - by { let (to, from) = a.split_at_mut((j + by) * s); for (t, f) in to[j * s..].iter_mut().zip(&from[..s]) { *t |= f } }
            far += by;
        }
        for (v, n) in a.iter_mut().zip(&north) { *v |= n }
        Bits { w: self.w, h, a }
    }
    /// Those with nothing else within so many samples. Past the edges nothing is in the mask.
    pub fn shrunk(&self, r: usize) -> Bits {
        let mut out = Bits::mix([self], |[v]| !v).grown(r);
        let s = self.w / 64;
        for (j, row) in out.a.chunks_exact_mut(s).enumerate() {
            for v in row.iter_mut() { *v = if j < r || j + r >= self.h { 0 } else { !*v } }
            for i in 0..r { row[i / 64] &= !(1 << (i % 64)); row[s - 1 - i / 64] &= !(1 << (63 - i % 64)) }
        }
        out
    }
    /// All squares of 4 x 4 that lie in it as a whole.
    pub fn opened(&self) -> Bits {
        let (s, h) = (self.w / 64, self.h);
        // Two by two, and those again: marks for the first corner of each square, then back over the square.
        let mut core = self.a.clone();
        for by in [1, 2] {
            for k in 0..h * s { core[k] &= core[k] >> by | if (k + 1) % s > 0 { core[k + 1] << (64 - by) } else { 0 } }
            for k in 0..h * s { core[k] &= if k + by * s < h * s { core[k + by * s] } else { 0 } }
        }
        for by in [1, 2] {
            for k in (by * s..h * s).rev() { core[k] |= core[k - by * s] }
            for k in (0..h * s).rev() { core[k] |= core[k] << by | if k % s > 0 { core[k - 1] >> (64 - by) } else { 0 } }
        }
        Bits { w: self.w, h, a: core }
    }
    /// Those of some samples with at least `least` of this mask in the square of so many samples to each side.
    pub fn many(&self, ask: &Bits, r: usize, least: u32) -> Bits {
        let (w, h, s) = (self.w, self.h, self.w / 64);
        let (mut out, mut columns, mut run) = (Bits::new(w, h), vec![0u16; w], vec![0u32; w + 1]);
        let add = |c: &mut [u16], j: usize, by: u16| for (k, &v) in self.a[j * s..][..s].iter().enumerate() {
            let mut v = v;
            while v != 0 { let i = 64 * k + v.trailing_zeros() as usize; c[i] = c[i].wrapping_add(by); v &= v - 1 }
        };
        for j in 0..r.min(h) { add(&mut columns, j, 1) }
        for j in 0..h {
            if j + r < h { add(&mut columns, j + r, 1) }
            if j > r { add(&mut columns, j - r - 1, !0) }
            if ask.a[j * s..][..s].iter().all(|&v| v == 0) { continue }
            let mut sum = 0;
            for (r, &c) in run[1..].iter_mut().zip(&columns) { sum += c as u32; *r = sum }
            for k in 0..s {
                let mut v = ask.a[j * s + k];
                while v != 0 {
                    let i = 64 * k + v.trailing_zeros() as usize;
                    v &= v - 1;
                    if run[(i + r + 1).min(w)] - run[i.saturating_sub(r)] >= least { out.set(j * w + i) }
                }
            }
        }
        out
    }
    /// Goes on over the mask from some samples, from each to those about it, and tells of which it comes to after how many steps.
    #[inline] pub fn spread(&self, from: Vec<u32>, most: u32, mut tell: impl FnMut(usize, u32)) {
        let (s, h, mut left, mut todo) = (self.w / 64, self.h, self.a.clone(), from);
        for &a in &todo { left[a as usize / 64] &= !(1 << (a % 64)) }
        let mut at = 0;
        for step in 1..=most {
            let end = todo.len();
            if at == end { break }
            while at < end {
                let a = todo[at] as usize;
                at += 1;
                let (j, k, q) = (a / self.w, a % self.w / 64, a % 64);
                for b in j.saturating_sub(1)..(j + 2).min(h) {
                    // The three beside it at once.
                    let mut look = |k: usize, bits: u64| {
                        let mut v = left[b * s + k] & bits;
                        left[b * s + k] ^= v;
                        while v != 0 { let a = 64 * (b * s + k) + v.trailing_zeros() as usize; v &= v - 1; todo.push(a as u32); tell(a, step) }
                    };
                    look(k, if q == 0 { 3 } else { 7 << (q - 1) });
                    if q == 0 && k > 0 { look(k - 1, 1 << 63) }
                    if q == 63 && k + 1 < s { look(k + 1, 1) }
                }
            }
        }
    }
    /// Its parts, by runs.
    pub fn runs(&self, corners: bool) -> Runs {
        let (mut rows, mut all) = (vec![0u32], Vec::<[u32; 3]>::new());
        for row in self.a.chunks_exact(self.w / 64) {
            let begin = all.len();
            for (k, &v) in row.iter().enumerate() {
                let mut v = v;
                while v != 0 {
                    let i = v.trailing_zeros();
                    let (from, n) = (64 * k as u32 + i, (v >> i).trailing_ones());
                    match all[begin..].last_mut() { Some(r) if r[1] == from => r[1] += n, _ => all.push([from, from + n, 0]) }
                    v &= if i + n == 64 { 0 } else { !0 << (i + n) };
                }
            }
            rows.push(all.len() as u32);
        }
        Runs::joined(rows, all, corners)
    }
    /// Its parts, each as the numbers of its samples.
    pub fn parts(&self, corners: bool) -> Vec<Vec<u32>> {
        let runs = self.runs(corners);
        let mut size = vec![0; runs.count];
        for r in &runs.all { size[r[2] as usize - 1] += (r[1] - r[0]) as usize }
        let mut out: Vec<Vec<u32>> = size.into_iter().map(Vec::with_capacity).collect();
        for j in 0..self.h { for &[from, to, part] in runs.row(j) { let a = (j * self.w) as u32; out[part as usize - 1].extend(a + from..a + to) } }
        out
    }
}
impl Runs {
    /// Runs that touch by their sides, or also by corners, as parts.
    pub fn joined(rows: Vec<u32>, mut all: Vec<[u32; 3]>, corners: bool) -> Runs {
        fn top(up: &mut [u32], mut k: u32) -> u32 { while up[k as usize] != k { up[k as usize] = up[up[k as usize] as usize]; k = up[k as usize] } k }
        let (mut up, c) = ((0..all.len() as u32).collect::<Vec<_>>(), corners as u32);
        for j in 2..rows.len() {
            let (mut below, begin) = (rows[j - 2] as usize, rows[j - 1] as usize);
            for k in begin..rows[j] as usize {
                let [from, to, _] = all[k];
                while below < begin && all[below][1] + c <= from { below += 1 }
                for b in (below..begin).take_while(|&b| all[b][0] < to + c) {
                    let (p, q) = (top(&mut up, k as u32), top(&mut up, b as u32));
                    up[p.max(q) as usize] = p.min(q);
                }
            }
        }
        let mut count = 0;
        for k in 0..all.len() { let t = top(&mut up, k as u32) as usize; all[k][2] = if t == k { count += 1; count } else { all[t][2] } }
        Runs { rows, all, count: count as usize }
    }
}

/// Of each sample the number of the nearest that is marked, or `u32::MAX` where there is none, for rasters as large as the map: `nearest` on all threads.
pub fn closest(marked: impl Fn(usize) -> bool, w: usize, h: usize) -> Vec<u32> {
    const NONE: u32 = u32::MAX;
    // The row of the nearest in its column, by a sweep up and one down, then the lower hull of the parabolas along each row.
    let mut own = vec![NONE; w * h];
    for j in 0..h {
        let (below, own) = own.split_at_mut(j * w);
        for (i, o) in own[..w].iter_mut().enumerate() { *o = if marked(j * w + i) { j as u32 } else if j > 0 { below[(j - 1) * w + i] } else { NONE } }
    }
    for j in (0..h - 1).rev() {
        let (own, above) = own.split_at_mut((j + 1) * w);
        for (o, &a) in own[j * w..].iter_mut().zip(&above[..w]) { if a != NONE && (*o == NONE || a as i32 - (j as i32) < j as i32 - *o as i32) { *o = a } }
    }
    let mut out = vec![NONE; w * h];
    par::chunks(&mut out, w, |j, out| {
        let own = &own[j * w..][..w];
        let (mut hull, mut last) = (Vec::<(f64, usize, f64)>::new(), 0);  // From which column on a parabola lies lowest, its own column, and its height there and at 0.
        for i in (0..w).filter(|&i| own[i] != NONE) {
            let high = (own[i] as f64 - j as f64).powi(2) + (i * i) as f64;
            let from = loop {
                let Some(&(from, p, below)) = hull.last() else { break f64::MIN };
                let meet = (high - below) / (2 * (i - p)) as f64;
                if meet > from { break meet }
                hull.pop();
            };
            hull.push((from, i, high));
        }
        if hull.is_empty() { return }
        for (i, o) in out.iter_mut().enumerate() {
            while last + 1 < hull.len() && hull[last + 1].0 < i as f64 { last += 1 }
            let p = hull[last].1;
            *o = own[p] * w as u32 + p as u32
        }
    });
    out
}
/// Samples between two, by their numbers.
pub fn apart(a: usize, b: u32, w: usize) -> f32 { let b = b as usize; ((a % w).abs_diff(b % w) as f32).hypot((a / w).abs_diff(b / w) as f32) }
impl Bits {
    /// The nearest in it within eight samples of one, of several the one in the first column: the square of how far it lies, and its number. Not for samples at the edges.
    #[inline] pub fn near(&self, a: usize) -> Option<(usize, usize)> {
        let (i, j, mut best) = (a % self.w, a / self.w, None);
        if i < 8 || i + 8 >= self.w { return None }
        for step in 0..17 {
            // Its own row, then those below and above in turn until none can hold a nearer one.
            let dy = (step + 1) / 2;
            if best.is_some_and(|(d, _)| dy * dy > d) { break }
            let Some(y) = (if step % 2 > 0 { j.checked_sub(dy) } else { Some(j + dy).filter(|&y| y < self.h) }) else { continue };
            // Seventeen samples about the column.
            let p = y * self.w + i - 8;
            let v = (self.a[p / 64] >> (p % 64) | if p % 64 > 47 { self.a[p / 64 + 1] << (64 - p % 64) } else { 0 }) & 0x1FFFF;
            if v == 0 { continue }
            let (west, east) = (((v & 0x1FF) as u32).leading_zeros() as usize - 23, (v >> 8).trailing_zeros() as usize);
            let (far, to) = if west <= east { (west, y * self.w + i - west) } else { (east, y * self.w + i + east) };
            let d = far * far + dy * dy;
            if best.is_none_or(|(b, at)| (d, to % self.w, to) < (b, at % self.w, at)) { best = Some((d, to)) }
        }
        best
    }
}
/// Sums about some samples of a mask, weighed by how near they lie: what sums over squares of 2 `r` + 1 give twice over. `give` has the numbers of a word of the mask. `r`
/// is a power of two up to 16.
#[inline]
pub fn tents<const K: usize>(mask: &Bits, ask: &Bits, r: usize, give: impl Fn(usize) -> [[f32; 64]; K], mut tell: impl FnMut(usize, [f32; K])) {
    let (s, h, reach) = (ask.w / 64, ask.h, 2 * r);
    let held = h.min(128);
    let mut rows = vec![(false, [[0f32; 64]; K]); held];
    for k in 0..s {
        let mut next = 0;
        for j in 0..h {
            let mut v = ask.a[j * s + k];
            if v == 0 { continue }
            let about = j.saturating_sub(reach)..(j + reach + 1).min(h);
            for y in next.max(about.start)..about.end {
                // The word and those beside it.
                let (row, mut a) = (&mut rows[y % held], [[0f32; 192]; K]);
                row.0 = false;
                for q in (k.saturating_sub(1)..(k + 2).min(s)).filter(|q| mask.a[y * s + q] != 0) {
                    row.0 = true;
                    for (a, g) in a.iter_mut().zip(give(y * s + q)) { a[64 * (q + 1 - k)..][..64].copy_from_slice(&g) }
                }
                if row.0 { for (a, to) in a.iter_mut().zip(&mut row.1) {
                    let a: &mut [f32; 128] = a[64 - reach..].first_chunk_mut().unwrap();
                    for _ in 0..2 {
                        let (first, mut by) = (*a, 1);
                        while by < reach { for i in 0..128 - by { a[i] += a[i + by] } by *= 2 }
                        for i in 0..128 - reach { a[i] += first[i + reach] }
                    }
                    to.copy_from_slice(&a[..64]);
                } }
            }
            next = about.end;
            let mut sum = [[0f32; 64]; K];
            for (y, row) in about.map(|y| (y, &rows[y % held])).filter(|r| r.1.0) {
                let f = (reach + 1 - y.abs_diff(j)) as f32;
                for (sum, row) in sum.iter_mut().zip(&row.1) { for i in 0..64 { sum[i] += f * row[i] } }
            }
            while v != 0 { let i = v.trailing_zeros() as usize; v &= v - 1; tell(64 * (j * s + k) + i, std::array::from_fn(|q| sum[q][i])) }
        }
    }
}
