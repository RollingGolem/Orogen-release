//! An entropy coder: whole numbers as tokens and plain bits, each token by a table that its context chooses, in 32 states of rANS that a processor reads at once.
use super::file::bytes;

/// The bits of a state that choose a token, and the states.
pub const BITS: u32 = 11;
pub const LANES: usize = 32;
/// Tokens: numbers below 16, two for each doubling after, and the last before 24 plain bits.
pub const KINDS: usize = 40;
const ESCAPE: usize = KINDS - 1;

#[inline(always)] pub fn zigzag(v: i32) -> u32 { ((v << 1) ^ (v >> 31)) as u32 }
#[inline(always)] pub fn signed(u: u32) -> i32 { (u >> 1) as i32 ^ -((u & 1) as i32) }
/// A token, and how many plain bits follow it.
#[inline(always)] pub fn kind(u: u32) -> (usize, u32) {
    if u < 16 { return (u as usize, 0) }
    let b = 31 - u.leading_zeros();
    let t = 16 + 2 * (b as usize - 4) + (u >> (b - 1) & 1) as usize;
    if t < ESCAPE { (t, b - 1) } else { (ESCAPE, 24) }
}
/// What the plain bits of a token from 16 on are added to, and how many they are.
#[inline(always)] pub fn plain(token: u32) -> (u32, u32) {
    if token as usize == ESCAPE { (0, 24) } else { let (t, bits) = (token - 16, (token - 16) / 2 + 3); ((2 | t & 1) << bits, bits) }
}

/// How often each token stands in each context.
pub type Counts = Vec<[u64; KINDS]>;
/// Which table each context has, by the bytes of `map`, and the tables: how often each token stands, and by slot the token, how many slots that has and how many of them come before.
pub struct Tables { pub map: Vec<u8>, pub freq: Vec<[u16; KINDS]>, start: Vec<[u16; KINDS]>, pub slots: Vec<u32> }
impl Tables {
    /// Sorts contexts into so many tables, first by how large their tokens are on the mean, then each to the one that codes it in the fewest bits.
    pub fn sorted(counts: &Counts, tables: usize) -> Tables {
        let sum = |c: &[u64; KINDS]| c.iter().sum::<u64>();
        let mean = |c: &[u64; KINDS]| c.iter().enumerate().map(|(t, &k)| t as f64 * k as f64).sum::<f64>() / sum(c) as f64;
        let mut order: Vec<usize> = (0..counts.len()).filter(|&c| sum(&counts[c]) > 0).collect();
        order.sort_by(|&a, &b| mean(&counts[a]).total_cmp(&mean(&counts[b])));
        let share = |c: usize| (sum(&counts[c]) as f64).powf(0.7);
        let (all, mut run) = (order.iter().map(|&c| share(c)).sum::<f64>(), 0.0);
        let mut into: Vec<(usize, usize)> = order.iter().map(|&c| { let t = (run / all * tables as f64) as usize; run += share(c); (c, t.min(tables - 1)) }).collect();
        let mut merged = Vec::new();
        for turn in 0..16 {
            merged = vec![[0; KINDS]; tables];
            for &(c, t) in &into { for (m, k) in merged[t].iter_mut().zip(&counts[c]) { *m += k } }
            if turn == 15 { break }
            let cost: Vec<[f64; KINDS]> = merged.iter().map(|m: &[u64; KINDS]| { let n = sum(m) as f64 + 4.0; m.map(|k| (n / (k as f64 + 0.1)).log2()) }).collect();
            for (c, t) in &mut into {
                *t = (0..tables).map(|t| (counts[*c].iter().zip(&cost[t]).map(|(&n, b)| n as f64 * b).sum::<f64>(), t)).min_by(|a, b| a.0.total_cmp(&b.0)).unwrap().1
            }
        }
        let mut map = vec![0; counts.len()];
        for &(c, t) in &into { map[c] = t as u8 }
        Tables::of(map, merged.iter().map(shares).collect())
    }
    pub fn of(map: Vec<u8>, freq: Vec<[u16; KINDS]>) -> Tables {
        let (mut start, mut slots) = (Vec::new(), Vec::new());
        for f in &freq {
            let (mut s, mut at) = ([0u16; KINDS], 0u16);
            for k in 0..KINDS { s[k] = at; for q in 0..f[k] { slots.push(k as u32 | (f[k] as u32) << 6 | (q as u32) << 18) } at += f[k] }
            start.push(s);
        }
        Tables { map, freq, start, slots }
    }
    pub fn head(&self) -> Vec<u8> {
        [(self.map.len() as u32).to_le_bytes().as_slice(), &(self.freq.len() as u32).to_le_bytes(), &self.map, bytes(&self.freq)].concat()
    }
    /// From a head, and what follows it.
    pub fn open(head: &[u8]) -> (Tables, &[u8]) {
        let [a, b] = [0, 4].map(|k| u32::from_le_bytes(head[k..k + 4].try_into().unwrap()) as usize);
        let (map, rest) = head[8..].split_at(a);
        let (freq, rest) = rest.split_at(2 * KINDS * b);
        (Tables::of(map.to_vec(), freq.as_chunks::<{ 2 * KINDS }>().0.iter().map(|f| std::array::from_fn(|k| u16::from_le_bytes([f[2 * k], f[2 * k + 1]]))).collect()), rest)
    }
    /// The token by which a table can tell a number, how many plain bits follow, and its slots: how many and the first.
    pub fn slot(&self, table: usize, u: u32) -> (usize, u32, u32, u32) {
        let (k, bits) = kind(u);
        let (k, bits) = if self.freq[table][k] == 0 { (ESCAPE, 24) } else { (k, bits) };
        (k, bits, self.freq[table][k] as u32, self.start[table][k] as u32)
    }

    /// Numbers with their contexts, in the order in which `Lanes` reads them.
    pub fn packed(&self, symbols: &[(u16, u32)]) -> Vec<u8> {
        let (mut words, mut plain) = (Vec::<u16>::with_capacity(8192), Vec::new());
        let mut x = [1u32 << 16; LANES];
        let tokens: Vec<(u32, u32)> = symbols.iter().map(|&(c, u)| {
            let (_, bits, f, s) = self.slot(self.map[c as usize] as usize, u);
            if bits > 0 { plain.push((u & (1 << bits) - 1, bits)) }
            (f, s)
        }).collect();
        for (k, &(f, s)) in tokens.iter().enumerate().rev() {
            let x = &mut x[k % LANES];
            if *x >= f << 32 - BITS { words.push(*x as u16); *x >>= 16 }
            *x = ((*x / f) << BITS) + *x % f + s;
        }
        let mut out: Vec<u8> = x.iter().flat_map(|x| x.to_le_bytes()).collect();
        out.extend((words.len() as u32).to_le_bytes());
        out.extend(words.iter().rev().flat_map(|w| w.to_le_bytes()));
        let (mut held, mut n) = (0u64, 0);
        for (v, bits) in plain { held |= (v as u64) << n; n += bits; while n >= 8 { out.push(held as u8); held >>= 8; n -= 8 } }
        out.extend(held.to_le_bytes());
        out
    }
}
/// How many of the slots each token gets. Those too rare for one go the way of the last.
pub fn shares(c: &[u64; KINDS]) -> [u16; KINDS] {
    let n = c.iter().sum::<u64>().max(1) as f64;
    let mut f = c.map(|k| { let p = k as f64 / n; ((p * (1 << BITS) as f64).round() as u16).max((p > 3e-5) as u16) });
    f[ESCAPE] = f[ESCAPE].max(1);
    let top = (0..KINDS).max_by_key(|&k| f[k]).unwrap();
    f[top] = (f[top] as i32 + (1 << BITS) - f.iter().map(|&f| f as i32).sum::<i32>()) as u16;
    // A state has no room for a token that takes them all.
    if f[top] == 1 << BITS { f[top] -= 1; f[(top + 1) % KINDS] += 1 }
    f
}

/// Reads what `packed` wrote.
pub struct Lanes<'a> { tables: &'a Tables, raw: &'a [u8], x: [u32; LANES], at: *const u8, plain: usize, bit: usize }
impl<'a> Lanes<'a> {
    pub fn new(tables: &'a Tables, raw: &'a [u8]) -> Self {
        let word = |k: usize| u32::from_le_bytes(raw[4 * k..4 * k + 4].try_into().unwrap());
        Lanes { tables, raw, x: std::array::from_fn(word), at: raw[4 * LANES + 4..].as_ptr(), plain: 4 * LANES + 4 + 2 * word(LANES) as usize, bit: 0 }
    }
    /// So many numbers as there are contexts, a multiple of 32. The first context has the number `first`.
    #[inline]
    pub fn read(&mut self, first: usize, contexts: &[u8], out: &mut [i32]) {
        if unsafe { tokens(&mut self.x, &mut self.at, self.tables.map[first..].first_chunk().unwrap(), &self.tables.slots, contexts, out) } < 16 { return }
        for some in out.as_chunks_mut().0 {
            let mut long = long(some);
            while long != 0 {
                let o = &mut some[long.trailing_zeros() as usize];
                long &= long - 1;
                let (high, bits) = plain(*o as u32);
                let w = u64::from_le_bytes(self.raw[self.plain + self.bit / 8..][..8].try_into().unwrap()) >> (self.bit % 8);
                self.bit += bits as usize;
                *o = (high | w as u32 & (1 << bits) - 1) as i32;
            }
        }
    }
}

/// Which of sixteen tokens have plain bits after them.
#[inline(always)]
#[cfg(target_feature = "avx512f")]
fn long(some: &[i32; 16]) -> u16 { use std::arch::x86_64::*; unsafe { _mm512_cmpgt_epi32_mask(_mm512_loadu_si512(some.as_ptr().cast()), _mm512_set1_epi32(15)) } }
#[inline(always)]
#[cfg(not(target_feature = "avx512f"))]
fn long(some: &[i32; 16]) -> u16 { (0..16).fold(0, |all, k| all | ((some[k] > 15) as u16) << k) }

/// The tokens for so many contexts, a multiple of 32. Gives the greatest.
#[cfg(target_feature = "avx512vbmi2")]
unsafe fn tokens(x: &mut [u32; LANES], at: &mut *const u8, map: &[u8; 256], slots: &[u32], pair: &[u8], out: &mut [i32]) -> i32 { unsafe {
    use std::arch::x86_64::*;
    let all = |v: i32| _mm512_set1_epi32(v);
    let mut s: [__m512i; 2] = std::array::from_fn(|h| _mm512_loadu_si512(x.as_ptr().add(16 * h).cast()));
    let m: [__m512i; 4] = std::array::from_fn(|k| _mm512_loadu_si512(map.as_ptr().add(64 * k).cast()));
    let mut most = all(0);
    for k in (0..out.len()).step_by(LANES) {
        // Which table each has: a look-up in four registers.
        let p = _mm512_castsi256_si512(_mm256_loadu_si256(pair.as_ptr().add(k).cast()));
        let c = _mm512_castsi512_si256(_mm512_mask_blend_epi8(_mm512_movepi8_mask(p), _mm512_permutex2var_epi8(m[0], p, m[1]), _mm512_permutex2var_epi8(m[2], p, m[3])));
        for h in 0..2 {
            let c = _mm512_cvtepu8_epi32(if h == 0 { _mm256_castsi256_si128(c) } else { _mm256_extracti128_si256::<1>(c) });
            let t = _mm512_i32gather_epi32::<4>(_mm512_or_si512(_mm512_slli_epi32::<BITS>(c), _mm512_and_si512(s[h], all((1 << BITS) - 1))), slots.as_ptr().cast());
            let next = _mm512_add_epi32(_mm512_mullo_epi32(_mm512_and_si512(_mm512_srli_epi32::<6>(t), all(0xFFF)), _mm512_srli_epi32::<BITS>(s[h])), _mm512_srli_epi32::<18>(t));
            let few = _mm512_cmplt_epu32_mask(next, all(65536));
            let more = _mm512_maskz_expand_epi32(few, _mm512_cvtepu16_epi32(_mm256_loadu_si256((*at).cast())));
            s[h] = _mm512_mask_or_epi32(next, few, _mm512_slli_epi32::<16>(next), more);
            *at = at.add(2 * few.count_ones() as usize);
            let t = _mm512_and_si512(t, all(63));
            most = _mm512_max_epi32(most, t);
            _mm512_storeu_si512(out.as_mut_ptr().add(k + 16 * h).cast(), t);
        }
    }
    for h in 0..2 { _mm512_storeu_si512(x.as_mut_ptr().add(16 * h).cast(), s[h]) }
    _mm512_reduce_max_epi32(most)
} }

#[cfg(not(target_feature = "avx512vbmi2"))]
unsafe fn tokens(x: &mut [u32; LANES], at: &mut *const u8, map: &[u8; 256], slots: &[u32], pair: &[u8], out: &mut [i32]) -> i32 {
    let mut most = 0;
    for (pair, out) in pair.chunks_exact(LANES).zip(out.chunks_exact_mut(LANES)) {
        for ((x, &p), o) in x.iter_mut().zip(pair).zip(out) {
            let t = slots[(map[p as usize] as usize) << BITS | *x as usize & (1 << BITS) - 1];
            *x = (t >> 6 & 0xFFF) * (*x >> BITS) + (t >> 18);
            if *x < 65536 { unsafe { *x = *x << 16 | at.cast::<u16>().read_unaligned() as u32; *at = at.add(2) } }
            *o = (t & 63) as i32;
            most = most.max(*o);
        }
    }
    most
}
