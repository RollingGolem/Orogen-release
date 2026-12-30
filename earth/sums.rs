//! What the streams leave for the next bake, so that an edit does again only what it changes: the file `sums`, with records for blocks of patches. It is lost
//! without harm, for then all is done again.
use super::{ground::{GRID, key, place}, hashed};
use crate::catalog::{coder::{KINDS, LANES, Lanes, Tables, kind, shares}, file::{bytes, typed}, shelf::{Shelf, Writer}};
use std::io::Result;

/// Patches to a side of a block.
pub const BLOCK: usize = 4;
/// The number of the block of a patch, and those of the patches of a block.
pub fn block(patch: usize) -> usize { let (x, y) = place(patch); key(x / BLOCK as i32, y / BLOCK as i32) }
pub fn patches(block: usize) -> impl Iterator<Item = usize> {
    let ((x, y), n) = (place(block), BLOCK as i32);
    (0..n * n).map(move |k| key(x * n + k % n, y * n + k / n))
}

/// What a record tells of a block: what it is for the rest of the Earth, how the water of its patches runs and crosses their edges, and what of their lines counts
/// elsewhere.
#[derive(Clone, Copy)] pub enum Kind { Part = 1, Own = 2, Drawn = 3 }

/// The records as the last bake left them, and new ones. They count only with the streams that have their `mark`, and for whoever finds these anew
/// only by a step with the same `hash`.
pub struct Sums { path: String, hash: u64, mark: u64, shelf: Option<Shelf>, new: Vec<(u64, Vec<u8>)> }
impl Sums {
    pub fn open(root: &str, hash: Option<u64>, mark: u64) -> Sums {
        let path = format!("{root}/source/earth/sums");
        let shelf = Shelf::open(&path).ok().filter(|s| s.get(0).map(typed::<u64>).is_some_and(|own| own[1] == mark && hash.is_none_or(|h| h == own[0])));
        Sums { path, hash: hash.unwrap_or(0), mark, shelf, new: Vec::new() }
    }
    /// Whether nothing is known from before.
    pub fn bare(&self) -> bool { self.shelf.is_none() }
    fn number(kind: Kind, block: usize) -> u64 { (kind as u64) << 32 | block as u64 }
    pub fn get(&self, kind: Kind, block: usize) -> Option<&[u8]> { self.shelf.as_ref()?.get(Sums::number(kind, block)) }
    /// The blocks of which there are records.
    pub fn blocks(&self, kind: Kind) -> Vec<usize> {
        let first = Sums::number(kind, 0);
        self.shelf.iter().flat_map(|s| s.numbers()).filter(|n| n - n % (1 << 32) == first).map(|n| n as u32 as usize).collect()
    }
    /// A record, empty if there is nothing to tell. One that is as it was is not written.
    pub fn put(&mut self, kind: Kind, block: usize, record: Vec<u8>) {
        if self.get(kind, block).unwrap_or_default() != record { self.new.push((Sums::number(kind, block), record)) }
    }
    /// Writes what is new, and gives the mark of them all and how many bytes were written.
    pub fn done(mut self) -> Result<(u64, usize)> {
        if self.new.is_empty() { return Ok((self.mark, 0)) }
        self.new.sort_unstable();
        let mark = self.new.iter().fold(self.mark, |h, (number, record)| hashed(h ^ number, record));
        let mut w = if self.bare() { Writer::new(&self.path)? } else { Writer::more(&self.path)? };
        w.add(0, bytes(&[self.hash, mark]))?;
        for (number, record) in &self.new { w.add(*number, record)? }
        w.done()?;
        Ok((mark, self.new.iter().map(|r| r.1.len()).sum()))
    }
}

/// Columns of numbers below 2^24, each told with a table of its own.
#[derive(Default)] pub struct Columns(Vec<Vec<u32>>);
impl Columns {
    pub fn add(&mut self, numbers: impl IntoIterator<Item = u32>) { self.0.push(numbers.into_iter().collect()) }
    /// Longer numbers in several columns, each with so many bits, the lowest first.
    pub fn long(&mut self, numbers: &[u64], bits: &[u32]) {
        let mut from = 0;
        for &b in bits { self.add(numbers.iter().map(|n| (n >> from) as u32 & ((1 << b) - 1))); from += b }
    }
    pub fn packed(self) -> Vec<u8> {
        let (mut out, mut symbols, mut freq) = (vec![self.0.len() as u8], Vec::new(), Vec::new());
        for (c, column) in self.0.iter().enumerate() {
            let mut counts = [0; KINDS];
            for &v in column { debug_assert!(v < 1 << 24); counts[kind(v).0] += 1 }
            let f = if column.is_empty() { [0; KINDS] } else { shares(&counts) };
            out.extend((column.len() as u32).to_le_bytes());
            out.push(f.iter().filter(|&&n| n > 0).count() as u8);
            for (k, n) in f.iter().enumerate().filter(|f| *f.1 > 0) { out.push(k as u8); out.extend(n.to_le_bytes()) }
            symbols.extend(column.iter().map(|&v| (c as u16, v)));
            // Lanes are read all at once.
            let fill = column.first().copied().unwrap_or(0);
            symbols.resize(symbols.len().next_multiple_of(LANES), (c as u16, fill));
            freq.push(f);
        }
        out.extend(Tables::of((0..=255).collect(), freq).packed(&symbols));
        out
    }
}
/// The columns of a record, one after the other.
pub struct Read { columns: std::vec::IntoIter<Vec<u32>> }
impl Read {
    pub fn new(record: &[u8]) -> Read {
        let (mut at, mut counts, mut freq) = (1, Vec::new(), Vec::new());
        for _ in 0..record[0] {
            counts.push(u32::from_le_bytes(record[at..at + 4].try_into().unwrap()) as usize);
            let (many, mut f) = (record[at + 4] as usize, [0u16; KINDS]);
            at += 5;
            for e in record[at..at + 3 * many].chunks_exact(3) { f[e[0] as usize] = u16::from_le_bytes([e[1], e[2]]) }
            at += 3 * many;
            freq.push(f);
        }
        // Where a column is empty its table has no slots, but nobody asks for them.
        for f in &mut freq { if f.iter().all(|&n| n == 0) { f[0] = 1 << crate::catalog::coder::BITS } }
        let tables = Tables::of((0..=255).collect(), freq);
        let mut lanes = Lanes::new(&tables, &record[at..]);
        let columns = counts.iter().enumerate().map(|(c, &count)| {
            let mut out = vec![0i32; count.next_multiple_of(LANES)];
            let context = [c as u8; 64 * LANES];
            for out in out.chunks_mut(64 * LANES) { lanes.read(0, &context[..out.len()], out) }
            out.truncate(count);
            out.into_iter().map(|v| v as u32).collect()
        }).collect::<Vec<Vec<u32>>>();
        Read { columns: columns.into_iter() }
    }
    pub fn next(&mut self) -> Vec<u32> { self.columns.next().expect("a record of `sums` with too few columns") }
    pub fn long(&mut self, bits: &[u32]) -> Vec<u64> {
        let (mut out, mut from) = (Vec::new(), 0);
        for &b in bits {
            let column = self.next();
            out.resize(column.len(), 0u64);
            for (o, v) in out.iter_mut().zip(column) { *o |= (v as u64) << from }
            from += b;
        }
        out
    }
}
const _: () = assert!(GRID % BLOCK == 0);
