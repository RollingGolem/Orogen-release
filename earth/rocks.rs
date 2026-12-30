//! The kind of rock under each pixel of the map, an ID of `catalog/rock.rs`, which `climate.rs` lays beside the biomes, and where level ground is bare mud or salt.
use super::{climate::{laid, named, pixels}, edits::{self, Edit}, ground::Earth, store};
use crate::catalog::{par, rock};
use crate::worldgen::map::{AREA, pixel};

/// The bytes of `rocks.u8`: what the source has, which under ice and on bared shelves is what lies beside them, and what is known better.
pub fn bake(e: &Earth, edits: &[Edit]) -> Vec<u8> {
    let mut out = laid(e, "rocks-kinds");
    for r in edits::of(edits, "rocks") { lay(e, &mut out, r, [1, 2, 3, 4].map(|k| r.number(k))) }
    for r in edits::of(edits, "rock") {
        let [lat, lon, wide, high] = [1, 2, 3, 4].map(|k| r.number(k));
        let (up, across) = (high / 222.4, wide / 222.4 / lat.to_radians().cos());
        lay(e, &mut out, r, [lat - up, lat + up, lon - across, lon + across]);
    }
    out
}

/// Lays a kind of rock over a part of the globe, south, north, west and east, at points 4 km apart.
fn lay(e: &Earth, out: &mut [u8], line: &Edit, [south, north, west, east]: [f64; 4]) {
    let (kind, step) = (named(&rock::IDS, &line.words[0]), 0.036);
    let rows = ((north - south) / step) as usize + 1;
    let pixels = par::map(rows + 1, |j| {
        let lat = south + (north - south) * j as f64 / rows as f64;
        let columns = ((east - west) * lat.to_radians().cos() / step) as usize + 1;
        (0..=columns).map(|i| { let [x, y] = e.sheet.place(lat, west + (east - west) * i as f64 / columns as f64); pixel(x, y) }).collect::<Vec<_>>()
    });
    for p in pixels.into_iter().flatten() { out[p] = kind }
}

/// The bytes of `salt.u8`: the share of each pixel, of 255, that is bare level mud or salt.
pub fn salt(e: &Earth) -> Vec<u8> {
    let mut out = vec![0; AREA];
    for (p, v) in pixels(e).into_iter().zip(store::read::<u8>(&e.root, "rocks-salt").unwrap()) { out[p as usize] = v }
    out
}
