//! Files of records that are told by numbers. New records go to the end of a file and then a new list of all, so that a change writes little.
use super::file::{Map, bytes, typed};
use std::fs::{self, File, OpenOptions};
use std::io::{Error, Result, Seek, SeekFrom, Write};

const MAGIC: [u8; 8] = *b"OROGEN\x02\0";
/// The magic, then where the list of records begins and how many it has.
const HEAD: usize = 64;
/// A record's number, where it begins and how many bytes it has.
type Entry = [u64; 3];

/// A file as it was when it was opened. Its records stay mapped as long as it lives.
pub struct Shelf { bytes: Map, list: usize, count: usize }

impl Shelf {
    pub fn open(path: &str) -> Result<Shelf> {
        let bytes = Map::open(path).map_err(|e| Error::other(format!("{path}: {e}")))?;
        if bytes.len() < HEAD || bytes[..8] != MAGIC { return Err(Error::other(format!("{path} is no file of records"))) }
        let word = |k: usize| u64::from_le_bytes(bytes[8 * k..8 * k + 8].try_into().unwrap()) as usize;
        let (list, count) = (word(1), word(2));
        Ok(Shelf { bytes, list, count })
    }
    fn entries(&self) -> &[Entry] { typed(&self.bytes[self.list..][..self.count * size_of::<Entry>()]) }
    pub fn get(&self, number: u64) -> Option<&[u8]> {
        let list = self.entries();
        list.binary_search_by_key(&number, |e| e[0]).ok().map(|k| &self.bytes[list[k][1] as usize..][..list[k][2] as usize])
    }
    pub fn numbers(&self) -> impl Iterator<Item = u64> { self.entries().iter().map(|e| e[0]) }
    /// Bytes that no record holds any more.
    pub fn dead(&self) -> usize { self.bytes.len() - HEAD - self.count * size_of::<Entry>() - self.entries().iter().map(|e| e[2] as usize).sum::<usize>() }
    pub fn len(&self) -> usize { self.bytes.len() }
}

/// Writes records one by one, in any order.
pub struct Writer { path: String, file: File, at: u64, list: Vec<Entry>, whole: bool }
impl Writer {
    /// A file of its own, which takes the place of the old one when it is done.
    pub fn new(path: &str) -> Result<Writer> {
        let mut file = File::create(format!("{path}.part"))?;
        file.write_all(&[0; HEAD])?;
        Ok(Writer { path: path.into(), file, at: HEAD as u64, list: Vec::new(), whole: true })
    }
    /// More records for a file, or new ones in place of old. Whoever has it open still reads the old ones.
    pub fn more(path: &str) -> Result<Writer> {
        if !fs::exists(path)? { return Writer::new(path) }
        let list = Shelf::open(path)?.entries().to_vec();
        let mut file = OpenOptions::new().read(true).write(true).open(path)?;
        let at = file.seek(SeekFrom::End(0))?;
        Ok(Writer { path: path.into(), file, at, list, whole: false })
    }
    /// An empty record takes the old one away.
    pub fn add(&mut self, number: u64, record: &[u8]) -> Result<()> {
        // Numbers in a record may be read where they lie.
        let gap = self.at.next_multiple_of(8) - self.at;
        self.file.write_all(&[0; 8][..gap as usize])?;
        self.at += gap;
        self.file.write_all(record)?;
        self.list.push([number, self.at, record.len() as u64]);
        self.at += record.len() as u64;
        Ok(())
    }
    pub fn done(mut self) -> Result<()> {
        // Of two records with the same number the later one counts.
        self.list.sort_by_key(|e| (e[0], e[1]));
        let mut list: Vec<Entry> = Vec::with_capacity(self.list.len());
        for e in &self.list { if list.last().is_some_and(|l| l[0] == e[0]) { list.pop(); } list.push(*e) }
        list.retain(|e| e[2] > 0);
        let at = self.at.next_multiple_of(8);
        self.file.write_all(&[0; 8][..(at - self.at) as usize])?;
        self.file.write_all(bytes(&list))?;
        let mut head = [0; HEAD];
        head[..8].copy_from_slice(&MAGIC);
        head[8..24].copy_from_slice(bytes(&[at, list.len() as u64]));
        // What the head tells of must be there before it does.
        if !self.whole { self.file.sync_data()? }
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(&head)?;
        if self.whole { fs::rename(format!("{}.part", self.path), &self.path)? }
        Ok(())
    }
}

/// Writes a file anew without its dead bytes, once these are a fifth of it.
pub fn swept(path: &str) -> Result<()> {
    let s = Shelf::open(path)?;
    if 5 * s.dead() < s.len() { return Ok(()) }
    let mut w = Writer::new(path)?;
    for e in s.entries() { w.add(e[0], &s.bytes[e[1] as usize..][..e[2] as usize])? }
    w.done()
}
