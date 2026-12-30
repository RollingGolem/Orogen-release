//! What the bake rests on: arrays of plain numbers by their names, packed into the file `books`.
use crate::catalog::{rng, shelf::Shelf, squeeze};
use std::io::{Error, Result};

/// A kind of number, by its name in the file.
pub trait Plain: Copy { const NAME: &'static str; }
macro_rules! plain { ($($t:ty),*) => { $(impl Plain for $t { const NAME: &'static str = stringify!($t); })* } }
plain!(u8, i8, bool, u16, i16, u32, i32, u64, i64, f32, f64);

fn path(root: &str) -> String { format!("{root}/source/earth/books") }
fn number(name: &str) -> u64 { name.bytes().fold(0, |h, b| rng::mix(h ^ b as u64)) }
/// An array of numbers, the slowest side first. A record begins with a line that tells the name, the kind of number and the sides.
pub fn read<T: Plain>(root: &str, name: &str) -> Result<Vec<T>> {
    let shelf = Shelf::open(&path(root))?;
    let wrong = |what: &str| Error::other(format!("source/earth/books: {name} {what}"));
    let record = shelf.get(number(name)).ok_or_else(|| wrong("is not there"))?;
    let end = record.iter().position(|&b| b == b'\n').ok_or_else(|| wrong("has no head"))?;
    let words: Vec<&str> = str::from_utf8(&record[..end]).map_err(Error::other)?.split_whitespace().collect();
    if words[..2] != [name, T::NAME] { return Err(wrong(&format!("holds {}, not {}", words[1], T::NAME))) }
    let sides: Vec<usize> = words[2..].iter().map(|w| w.parse().map_err(Error::other)).collect::<Result<_>>()?;
    let (raw, count) = (squeeze::unpacked(&record[end + 1..]), sides.iter().product::<usize>());
    if raw.len() * 8 < count * size_of::<T>() { return Err(wrong("is cut short")) }
    let mut all = Vec::<T>::with_capacity(count);
    unsafe { std::ptr::copy_nonoverlapping(raw.as_ptr().cast(), all.as_mut_ptr(), count); all.set_len(count) }
    Ok(all)
}
