//! Files under target/orogen-cache, each named after a hash of what it was made from.
use std::{collections::HashSet, fs, io::Result, process};

fn folder(root: &str, name: &str) -> String { format!("{root}/target/orogen-cache/{name}") }

pub fn read(root: &str, name: &str, hash: u64) -> Option<Vec<u8>> { fs::read(format!("{}/{hash:016x}", folder(root, name))).ok() }

/// The latest complete file. Ignore the numbered drafts of writers.
pub fn latest(root: &str, name: &str, limit: u64) -> Option<Vec<u8>> {
    let (_, path, size) = fs::read_dir(folder(root, name)).ok()?.flatten().filter_map(|f| {
        if f.file_name().len() != 16 { return None }
        let info = f.metadata().ok()?;
        Some((info.modified().ok()?, f.path(), info.len()))
    }).max()?;
    if size > limit { return None }
    fs::read(path).ok()
}

/// Every file of a folder.
pub fn all(root: &str, name: &str) -> Vec<Vec<u8>> {
    fs::read_dir(folder(root, name)).into_iter().flatten().filter_map(|file| fs::read(file.ok()?.path()).ok()).collect()
}

/// Failing costs the next run its time and nothing else.
fn attempt(work: impl FnOnce() -> Result<()>) { if let Err(e) = work() { eprintln!("cache: {e}") } }

/// Writes a file and deletes the oldest of its folder until `most` remain.
pub fn write(root: &str, name: &str, hash: u64, bytes: &[u8], most: usize) {
    attempt(|| {
        let folder = folder(root, name);
        let (file, draft) = (format!("{folder}/{hash:016x}"), format!("{folder}/{}", process::id()));
        fs::create_dir_all(&folder)?;
        fs::write(&draft, bytes)?;
        fs::rename(draft, file)?;
        let mut files = vec![];
        for file in fs::read_dir(folder)? {
            let (path, about) = file.and_then(|f| Ok((f.path(), f.metadata()?)))?;
            if about.is_file() { files.push((about.modified()?, path)) }
        }
        files.sort();
        files.iter().rev().skip(most).try_for_each(|(_, file)| fs::remove_file(file))
    })
}

/// The file that lists keys, and the keys in one.
pub fn listed(keys: &[u64]) -> Vec<u8> { keys.iter().flat_map(|key| key.to_le_bytes()).collect() }
pub fn keys(list: &[u8]) -> Vec<u64> { list.as_chunks().0.iter().map(|key| u64::from_le_bytes(*key)).collect() }

/// Deletes the files of a folder whose keys none of the lists in another folder holds.
pub fn sweep(root: &str, name: &str, lists: &str) {
    attempt(|| {
        let mut held = HashSet::new();
        for list in fs::read_dir(folder(root, lists))? { held.extend(keys(&fs::read(list?.path())?).iter().map(|key| format!("{key:016x}"))) }
        for file in fs::read_dir(folder(root, name))? {
            let file = file?;
            if !file.file_name().to_str().is_some_and(|name| held.contains(name)) { fs::remove_file(file.path())? }
        }
        Ok(())
    })
}
