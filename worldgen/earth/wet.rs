//! What stands on a square besides its measured ground: its waters with their levels, and ground that the rules laid. Coded whole, by what lies about each sample.
use crate::catalog::coder::{BITS, Counts, KINDS, Tables, kind, plain, signed, zigzag};

/// What a sample is. `SUNKEN` is dry land below the sea that the sea does not reach, and `SOUNDED` a lake whose bed is known.
pub const LAND: u8 = 0;
pub const SEA: u8 = 1;
pub const LAKE: u8 = 2;
pub const RIVER: u8 = 3;
pub const SUNKEN: u8 = 4;
pub const SOUNDED: u8 = 5;
pub const fn watery(kind: u8) -> bool { kind == LAKE || kind == RIVER || kind == SOUNDED }
/// A height is told as 1 + the quarter metres above -500 m, `ZERO` at the level of the sea.
pub const ZERO: i32 = 2001;
/// Where the measured ground holds.
pub const AS_IS: i32 = i32::MIN;

/// Rows from the south of kinds, of the levels of waters, which are nothing elsewhere, and of ground that lies otherwise than measured, or the beds of lakes.
#[derive(Clone, Default, PartialEq)]
pub struct Stand { pub kind: Vec<u8>, pub level: Vec<i32>, pub laid: Vec<i32> }
impl Stand {
    pub fn plain(n: usize, kind: u8) -> Stand { Stand { kind: vec![kind; n * n], level: vec![0; n * n], laid: vec![AS_IS; n * n] } }
    /// Nothing but land as it was measured.
    pub fn bare(&self) -> bool { self.kind.iter().all(|&k| k == LAND) && self.laid.iter().all(|&z| z == AS_IS) }
}

/// Samples to a side of the blocks that are told at once if all of it is the same.
const BLOCK: usize = 8;
/// A sample that is not told yet, and a block of several kinds.
const OPEN: u8 = 6;
const MIXED: u8 = 6;
const EDGE: usize = 7;

/// Where the contexts of each question begin.
const SAMPLE: usize = 64;
const BASE: usize = SAMPLE + 7 * 7 * 7 * 7;
const EVEN: usize = BASE + 6;
const LEVEL: usize = EVEN + 6;
const ANY: usize = LEVEL + 24;
const PLACE: usize = ANY + 1;
const SPOT: usize = PLACE + 16;
const VALUE: usize = SPOT + 162;
const CONTEXTS: usize = VALUE + 16;
const TABLES: usize = 64;

/// Says or hears one number after another, each by its context.
trait Talk { fn tell(&mut self, context: usize, known: impl FnOnce() -> u32) -> u32; }

struct Counter<'a>(&'a mut Counts);
impl Talk for Counter<'_> { fn tell(&mut self, context: usize, known: impl FnOnce() -> u32) -> u32 { let u = known(); self.0[context][kind(u).0] += 1; u } }

/// Slots of each token and the first of them, or bits as they are, whose first number is 0.
struct Writer<'a> { tables: &'a Tables, said: Vec<(u32, u32, u32)> }
impl Talk for Writer<'_> {
    fn tell(&mut self, context: usize, known: impl FnOnce() -> u32) -> u32 {
        let u = known();
        let (_, bits, f, s) = self.tables.slot(self.tables.map[context] as usize, u);
        self.said.push((f, s, 0));
        let (mut rest, mut bits) = (u & ((1u64 << bits) - 1) as u32, bits);
        while bits > 0 { let b = bits.min(12); self.said.push((0, rest & (1 << b) - 1, b)); rest >>= b; bits -= b }
        u
    }
}
impl Writer<'_> {
    fn done(self) -> Vec<u8> {
        let (mut x, mut words) = (1u32 << 16, Vec::<u16>::new());
        for (f, s, b) in self.said.into_iter().rev() {
            let limit = if f == 0 { 32 - b } else { 0 };
            if f == 0 { if x >= 1 << limit { words.push(x as u16); x >>= 16 } x = x << b | s } else {
                if x >= f << 32 - BITS { words.push(x as u16); x >>= 16 }
                x = ((x / f) << BITS) + x % f + s
            }
        }
        x.to_le_bytes().into_iter().chain(words.iter().rev().flat_map(|w| w.to_le_bytes())).collect()
    }
}

struct Reader<'a> { tables: &'a Tables, x: u32, rest: &'a [u8] }
impl<'a> Reader<'a> {
    fn new(tables: &'a Tables, record: &'a [u8]) -> Self { let (x, rest) = record.split_first_chunk().unwrap(); Reader { tables, x: u32::from_le_bytes(*x), rest } }
    #[inline(always)]
    fn refill(&mut self) {
        if self.x < 65536 {
            let (next, rest) = self.rest.split_first_chunk().unwrap();
            (self.x, self.rest) = (self.x << 16 | u16::from_le_bytes(*next) as u32, rest)
        }
    }
    #[cold]
    fn plain(&mut self, token: u32) -> u32 {
        let (high, bits) = plain(token);
        let (mut value, mut at) = (0, 0);
        while at < bits { let b = (bits - at).min(12); value |= (self.x & (1 << b) - 1) << at; self.x >>= b; self.refill(); at += b }
        high | value
    }
}
impl Talk for Reader<'_> {
    #[inline(always)]
    fn tell(&mut self, context: usize, _: impl FnOnce() -> u32) -> u32 {
        let slot = self.tables.slots[(self.tables.map[context] as usize) << BITS | self.x as usize & (1 << BITS) - 1];
        self.x = (slot >> 6 & 0xFFF) * (self.x >> BITS) + (slot >> 18);
        self.refill();
        let token = slot & 63;
        if token < 16 { token } else { self.plain(token) }
    }
}
/// What `walk` works in: rasters with a row and a column more on every side than the square, and whether any ground on it was laid.
#[derive(Default)] struct Room { kinds: Vec<u8>, levels: Vec<i32>, laid: Vec<i32>, any: bool }
fn with_room<T>(work: impl FnOnce(&mut Room) -> T) -> T { thread_local!(static ROOM: std::cell::RefCell<Room> = Default::default()); ROOM.with_borrow_mut(work) }
impl Room {
    /// Calls with each row of a square, `n` samples to a side: kinds, levels, and laid ground, which is empty if there is none.
    fn rows(&self, n: usize, mut each: impl FnMut(usize, &[u8], &[i32], &[i32])) {
        for j in 0..n {
            let row = (j + 1) * (n + 2) + 1..(j + 1) * (n + 2) + 1 + n;
            each(j, &self.kinds[row.clone()], &self.levels[row.clone()], if self.any { &self.laid[row] } else { &[] })
        }
    }
}
/// Tells all of a square, `n` samples to a side, or finds it out. `from` is what is told.
fn walk(t: &mut impl Talk, n: usize, from: &Stand, Room { kinds, levels, laid, any }: &mut Room) {
    let (m, p) = (n / BLOCK, n + 2);
    // The samples of a block, by their places in the square and in the rasters with a row and a column more on every side; and the first ones of its rows there.
    let samples = |b: usize| {
        let (x, y) = (b % m * BLOCK, b / m * BLOCK);
        (0..BLOCK * BLOCK).map(move |k| ((y + k / BLOCK) * n + x + k % BLOCK, (y + k / BLOCK + 1) * p + x + k % BLOCK + 1))
    };
    let rows = |b: usize| { let first = (b / m * BLOCK + 1) * p + b % m * BLOCK + 1; (0..BLOCK).map(move |j| first + j * p) };
    kinds.clear(); kinds.resize(p * p, OPEN);
    let mut class = vec![0u8; m * m];
    let beside = |class: &[u8], b: usize, edge: usize| (if b % m > 0 { class[b - 1] as usize } else { edge }, if b >= m { class[b - m] as usize } else { edge });
    for b in 0..m * m {
        let (west, south) = beside(&class, b, EDGE);
        class[b] = t.tell(8 * west + south, || {
            let mut all = samples(b).map(|(a, _)| from.kind[a]);
            let first = all.next().unwrap();
            (if all.all(|k| k == first) { first } else { MIXED }) as u32
        }) as u8;
        if class[b] != MIXED { for q in rows(b) { kinds[q..q + BLOCK].fill(class[b]) } }
    }
    for b in 0..m * m { if class[b] == MIXED { for (a, q) in samples(b) {
        let context = SAMPLE + kinds[q - 1] as usize + 7 * (kinds[q - p] as usize + 7 * (kinds[q - p - 1] as usize + 7 * kinds[q - p + 1] as usize));
        kinds[q] = t.tell(context, || from.kind[a] as u32) as u8;
    } } }
    // Levels: a block at once where it has but one.
    levels.clear(); levels.resize(p * p, 0);
    let (mut last, mut even) = (ZERO, 1);
    for b in 0..m * m {
        if class[b] != MIXED && !watery(class[b]) { continue }
        let mut wet = [(0, 0); BLOCK * BLOCK];
        let mut count = 0;
        for (a, q) in samples(b) { wet[count] = (a, q); count += watery(kinds[q]) as usize; if count == wet.len() { break } }
        if count == 0 { continue }
        let near = |levels: &[i32], q: usize| [q - 1, q - p, q - p - 1, q - p + 1].into_iter().find(|&q| levels[q] != 0).map(|q| levels[q]);
        let (first, q) = wet[0];
        let (kind, found) = ((kinds[q] == RIVER) as usize + 2 * (kinds[q] == SOUNDED) as usize, near(levels, q));
        let base = found.unwrap_or(last);
        last = base + signed(t.tell(BASE + 2 * kind + found.is_some() as usize, || zigzag(from.level[first] - base)));
        levels[q] = last;
        even = t.tell(EVEN + 2 * kind + even as usize, || wet[..count].iter().all(|w| from.level[w.0] == from.level[first]) as u32);
        if even == 1 { for &(_, q) in &wet[1..count] { levels[q] = last } continue }
        for &(a, q) in &wet[1..count] {
            let (west, south) = (levels[q - 1], levels[q - p]);
            let base = if west != 0 { west } else if south != 0 { south } else { near(levels, q).unwrap_or(last) };
            let calm = if west != 0 && south != 0 { ((west - south).unsigned_abs().min(4) + 1) as usize } else { 0 };
            last = base + signed(t.tell(LEVEL + 6 * (kinds[q] == RIVER) as usize + calm + 12 * (levels[q - p + 1] != 0) as usize, || zigzag(from.level[a] - base)));
            levels[q] = last;
        }
    }
    // Ground that was laid.
    *any = t.tell(ANY, || from.laid.iter().any(|&z| z != AS_IS) as u32) == 1;
    if *any {
        laid.clear(); laid.resize(p * p, AS_IS);
        for b in 0..m * m {
            let (west, south) = beside(&class, b, 3);
            let (west, south) = if b == 0 { (3, 3) } else { (west.min(3), south.min(3)) };
            class[b] = t.tell(PLACE + 4 * west + south, || match samples(b).filter(|s| from.laid[s.0] != AS_IS).count() { 0 => 0, 64 => 1, _ => 2 }) as u8;
        }
        // 2 for a sample that is not told yet.
        let mut there = vec![2u8; p * p];
        for b in 0..m * m { if class[b] != 2 { for q in rows(b) { there[q..q + BLOCK].fill(class[b]) } } }
        for b in 0..m * m { if class[b] == 2 { for (a, q) in samples(b) {
            let context = there[q - 1] as usize + 3 * (there[q - p] as usize + 3 * (there[q - p - 1] as usize + 3 * there[q - p + 1] as usize));
            there[q] = t.tell(SPOT + 2 * context + watery(kinds[q]) as usize, || (from.laid[a] != AS_IS) as u32) as u8;
        } } }
        let mut last = ZERO;
        for (j, k) in (0..n).flat_map(|j| (0..n).step_by(8).map(move |k| (j, k))) {
            let mut some = u64::from_le_bytes(*there[(j + 1) * p + k + 1..].first_chunk().unwrap());
            while some != 0 {
                let i = k + some.trailing_zeros() as usize / 8;
                some &= some - 1;
                let (a, q) = (j * n + i, (j + 1) * p + i + 1);
                let (west, south, corner) = (laid[q - 1], laid[q - p], laid[q - p - 1]);
                let (base, context) = match (west != AS_IS, south != AS_IS) {
                    (true, true) => {
                        let base = if corner == AS_IS { west + south >> 1 } else { (west + south - corner).clamp(west.min(south), west.max(south)) };
                        let rough = (west - south).unsigned_abs() + if corner == AS_IS { 4 } else { (west - corner).unsigned_abs() };
                        (base, (32 - rough.leading_zeros()).min(11) as usize)
                    }
                    (true, false) => (west, 12),
                    (false, true) => (south, 13),
                    _ => (last, 14),
                };
                last = base + signed(t.tell(VALUE + context, || zigzag(from.laid[a] - base)));
                laid[q] = last;
            }
        }
    }
}

/// The coder with its tables. A record holds a square at several levels, the coarsest first.
pub struct Coder(pub Tables);
impl Coder {
    pub fn new(counts: &Counts) -> Coder { Coder(Tables::sorted(counts, TABLES)) }
    pub fn open(head: &[u8]) -> (Coder, &[u8]) { let (tables, rest) = Tables::open(head); (Coder(tables), rest) }
    pub fn packed(&self, squares: &[Stand]) -> Vec<u8> {
        let mut w = Writer { tables: &self.0, said: Vec::new() };
        with_room(|room| for s in squares { walk(&mut w, s.kind.len().isqrt(), s, room) });
        w.done()
    }
    /// The last of so many squares, of which the first has `n` samples to a side and each other twice as many.
    pub fn read(&self, record: &[u8], n: usize, count: usize) -> Stand {
        let all = n * n << 2 * (count - 1);
        let mut out = Stand { kind: Vec::with_capacity(all), level: Vec::with_capacity(all), laid: Vec::with_capacity(all) };
        self.rows(record, n, count, |_, kinds, levels, laid| {
            out.kind.extend_from_slice(kinds);
            out.level.extend_from_slice(levels);
            if laid.is_empty() { out.laid.resize(out.kind.len(), AS_IS) } else { out.laid.extend_from_slice(laid) }
        });
        out
    }
    /// The same row by row: kinds, levels, and laid ground, which is empty where the square has none.
    pub fn rows(&self, record: &[u8], n: usize, count: usize, each: impl FnMut(usize, &[u8], &[i32], &[i32])) {
        let (mut r, none) = (Reader::new(&self.0, record), Stand::default());
        with_room(|room| { for k in 0..count { walk(&mut r, n << k, &none, room) } room.rows(n << count - 1, each) })
    }
}
/// How often each number stands in each context, from which `Coder::new` makes tables. Every context counts a little.
pub fn counts() -> Counts { let mut c = vec![[0; KINDS]; CONTEXTS]; for c in &mut c { c[0] = 1; c[KINDS - 1] = 1 } c }
pub fn count(squares: &[Stand], counts: &mut Counts) { with_room(|room| for s in squares { walk(&mut Counter(counts), s.kind.len().isqrt(), s, room) }) }

/// The same a level coarser: what most of the nine samples about every second one are, and the mean of their levels and of ground that was laid. `over` has a row and a
/// column more on every side than the square, `n` samples to a side of it.
pub fn coarser(over: &Stand, n: usize) -> Stand {
    let (w, half) = (n + 2, n / 2);
    let mut out = Stand { kind: Vec::with_capacity(half * half), level: Vec::with_capacity(half * half), laid: vec![AS_IS; half * half] };
    // Where a sample is another than the one after it, or the one above, or was laid. Only where that is so about a sample there is anything to count.
    let (mut other, mut above) = (vec![0u8; w * w], vec![0u8; w * w]);
    fn differ<T: PartialEq>(on: &mut [u8], a: &[T], b: &[T]) { for ((o, a), b) in on.iter_mut().zip(a).zip(b) { *o |= (a != b) as u8 } }
    differ(&mut other, &over.kind, &over.kind[1..]); differ(&mut other, &over.level, &over.level[1..]);
    differ(&mut above, &over.kind, &over.kind[w..]); differ(&mut above, &over.level, &over.level[w..]);
    for by in [0, 1] { for (o, z) in other.iter_mut().zip(&over.laid[by..]) { *o |= (*z != AS_IS) as u8 } }
    let (mut some, mut mixed) = (vec![0u8; n], Vec::with_capacity(half * half / 8));
    for (j, q) in (0..half).map(|j| (j, 2 * j * w)) {
        out.kind.extend(over.kind[q..][..n].iter().step_by(2));
        out.level.extend(over.level[q..][..n].iter().step_by(2));
        let [a, b, c] = [0, 1, 2].map(|r| &other[q + r * w..][..n]);
        for ((((s, a), b), c), (d, e)) in some.iter_mut().zip(a).zip(b).zip(c).zip(above[q..].iter().zip(&above[q + w..])) { *s = a | b | c | d | e }
        for ((s, (a, b)), c) in some.iter_mut().zip(a[1..].iter().zip(&b[1..])).zip(&c[1..]) { *s |= a | b | c }
        for (k, two) in some.chunks_exact(2).enumerate() { if two[0] != 0 { mixed.push(j * half + k) } }
    }
    for a in mixed {
        let q = (2 * (a / half) + 1) * w + 2 * (a % half) + 1;
        let mut share = [0i32; 6];
        for (b, near) in [(q - w - 1, 1), (q - w, 2), (q - w + 1, 1), (q - 1, 2), (q, 4), (q + 1, 2), (q + w - 1, 1), (q + w, 2), (q + w + 1, 1)] {
            share[over.kind[b] as usize] += near
        }
        let (dry, wet) = (share[LAND as usize] + share[SUNKEN as usize], share[LAKE as usize] + share[RIVER as usize] + share[SOUNDED as usize]);
        let group: &[u8] = if dry >= wet && dry >= share[SEA as usize] { &[LAND, SUNKEN] } else if wet >= share[SEA as usize] { &[LAKE, RIVER, SOUNDED] } else {
            &[SEA]
        };
        let kind = *group.iter().rev().max_by_key(|&&k| share[k as usize]).unwrap();
        out.kind[a] = kind;
        let (mut level, mut laid) = ((0, 0), (0, 0));
        for (b, near) in [(q - w - 1, 1), (q - w, 2), (q - w + 1, 1), (q - 1, 2), (q, 4), (q + 1, 2), (q + w - 1, 1), (q + w, 2), (q + w + 1, 1)] {
            if !group.contains(&over.kind[b]) { continue }
            if watery(kind) { level = (level.0 + near * over.level[b], level.1 + near) }
            if over.laid[b] != AS_IS { laid = (laid.0 + near * over.laid[b], laid.1 + near) }
        }
        out.level[a] = if watery(kind) { (2 * level.0 + level.1).div_euclid(2 * level.1) } else { 0 };
        if laid.1 >= 8 || laid.1 > 0 && over.laid[q] != AS_IS { out.laid[a] = (2 * laid.0 + laid.1).div_euclid(2 * laid.1) }
    }
    out
}
