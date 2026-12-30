//! The file of each model, laid out as the GPU reads it, so that a start only maps it.
use super::cluster;
use crate::catalog::file::{Map, bytes, typed};
use crate::catalog::{records::*, rng::mix, simd::*};
use std::io::{Error, IoSlice, Result, Write};
use std::{fs, slice};

/// Where the first section begins, after the bytes of each. All begin on a cache line.
const FIRST: usize = 64;

/// A model in its file.
pub struct Model<'a> {
    pub variant: Variant,
    pub clusters: &'a [Cluster],
    pub corners: &'a [Corner],
    /// Relative to the cluster's first corner. The records count bytes.
    pub triangles: &'a [[u8; 3]],
    pub voxels: &'a [Voxel],
    /// Layers of blocks that picture a tree, `VIEW_LAYERS` or none.
    pub views: &'a [u64],
}

pub struct Store { files: Vec<Map> }

pub fn path(folder: &str, key: u64) -> String { format!("{folder}/{key:016x}") }

/// Maps the models of these keys, unless one is missing or cut short.
pub fn open(folder: &str, keys: &[u64]) -> Option<Store> {
    let files = keys.iter().map(|&key| Map::open(&path(folder, key)).ok().filter(|file| sections(file).is_some())).collect::<Option<_>>()?;
    Some(Store { files })
}

fn sections(file: &[u8]) -> Option<[&[u8]; 6]> {
    let mut at = FIRST;
    let mut out = [&[][..]; 6];
    for (section, &size) in out.iter_mut().zip(typed::<u64>(file.get(..FIRST)?)) {
        *section = file.get(at..)?.get(..size as usize)?;
        at += (size as usize).next_multiple_of(64);
    }
    (at == file.len()).then_some(out)
}

impl Store {
    pub fn models(&self) -> Vec<Model<'_>> {
        self.files.iter().filter_map(|file| sections(file)).map(|[variant, clusters, corners, triangles, voxels, views]| Model {
            variant: typed(variant)[0], clusters: typed(clusters), corners: typed(corners),
            triangles: typed(triangles), voxels: typed(voxels), views: typed(views),
        }).collect()
    }
    /// Digest of all models, for checking that a change leaves them alone.
    pub fn hash(&self) -> u64 { self.files.iter().fold(0, |hash, file| words(hash, file)) }
}

/// Puts the file of a model in the place of `path` at once.
pub fn save(path: &str, m: &cluster::Model) -> Result<()> {
    let sections = [bytes(slice::from_ref(&m.variant)), bytes(&m.clusters), bytes(&m.corners), &m.triangles, bytes(&m.voxels), bytes(&m.views)];
    let mut sizes = [0; FIRST / 8];
    let mut parts = [IoSlice::new(&[]); 13];
    for (k, section) in sections.iter().enumerate() {
        sizes[k] = section.len() as u64;
        parts[2 * k + 1] = IoSlice::new(section);
        parts[2 * k + 2] = IoSlice::new(&[0; 64][..section.len().next_multiple_of(64) - section.len()]);
    }
    parts[0] = IoSlice::new(bytes(&sizes));
    let part = format!("{path}.{}.{:?}", std::process::id(), std::thread::current().id());
    let written = fs::File::create(&part)?.write_vectored(&parts)?;
    if written < parts.iter().map(|p| p.len()).sum() { let _ = fs::remove_file(&part); return Err(Error::other(format!("no room for {path}"))) }
    fs::rename(part, path)
}

/// Folds bytes into a hash, eight at a time.
pub fn words(hash: u64, bytes: &[u8]) -> u64 {
    let (whole, rest) = bytes.as_chunks();
    let h = whole.iter().fold(hash, |h, &word| mix(h ^ u64::from_le_bytes(word)));
    if rest.is_empty() { h } else { mix(h ^ rest.iter().rev().fold(0, |last, &b| last << 8 | b as u64)) }
}

impl Model<'_> {
    /// Calls `draw` with each cluster that meets the projected error budget while its replacement exceeds it.
    #[inline]
    pub fn cut(&self, eye: V, pixels: f32, mut draw: impl FnMut(&Cluster)) {
        let fine_enough = |[x, y, z, radius]: [f32; 4], error: f32| error * pixels <= (v3(x, y, z).distance(eye) - radius).max(1e-6);
        // Coarse errors descend, so the variant's sphere can rule out all that remain.
        for c in self.clusters.iter().take_while(|c| !fine_enough(self.variant.sphere, c.error[1])) {
            if fine_enough(c.fine, c.error[0]) && !fine_enough(c.coarse, c.error[1]) { draw(c) }
        }
    }
}
