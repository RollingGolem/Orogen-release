//! Parent-driven tile generation, from the whole Earth down to quarter-metre cells.
use super::ecology::{self, cover, planting};
use super::map::Map;
use super::tile::{self, Id, Tile};
use super::{amplify, relief, shores};
use crate::catalog::layout::{DRAINED, MAX_LEVEL};
use crate::catalog::{par, rng};

/// A tile from its parent, which every one but the first needs.
pub fn tile(m: &Map, id: Id, parent: Option<&Tile>) -> Tile { unclothed(m, id, parent, true) }

/// A tile whose ground is only seen if `drawn`. Without, it has no cover unless that shapes other tiles.
pub fn unclothed(m: &Map, id: Id, parent: Option<&Tile>, drawn: bool) -> Tile {
    let mut snow = Vec::new();
    let mut t = if let Some(p) = parent.filter(|_| id.level > DRAINED) {
        let shade = planting::shade(p, id);
        if cover::settled(id) { snow = cover::snowfield(p) }
        let t = amplify::tile(p, id, m, &shade, &snow);
        Tile { shade, ..t }
    } else {
        relief::tile(parent, id, m)
    };
    let (low, high) = t.height.iter().fold((i32::MAX, i32::MIN), |(low, high), &z| (low.min(z), high.max(z)));
    (t.min, t.max) = (tile::metres(low), tile::metres(high));
    if low < shores::REACH && (high > 0 || parent.is_some_and(|p| !p.salt.is_empty())) { shores::touch(&mut t, parent) }
    ecology::populate(&mut t, &snow, m, drawn);
    t
}

pub fn child_at(m: &Map, parent: &Tile, x: f64, y: f64) -> Tile { tile(m, parent.id.child(parent.id.quadrant(x, y)), Some(parent)) }

/// Latitudes and longitudes: the Grand Canyon, the Faroes, the Himalaya, the Amazon, the Sahara, the Bering Strait and the Antarctic.
pub const PROBES: [[f64; 2]; 7] = [[36.1, -112.1], [62.1, -7.4], [27.99, 86.92], [-3.1, -60.0], [23.0, 10.0], [65.5, -168.0], [-77.8, 166.7]];

/// Every tile down seven chains of terrain, in one number.
pub fn worldhash(m: &Map) -> u64 {
    let root = tile(m, tile::TOP, None);
    let top = root.hash(m);
    let chains = par::map(PROBES.len(), |k| {
        let [x, y] = m.sheet.place(PROBES[k][0], PROBES[k][1]);
        let mut parent = child_at(m, &root, x, y);
        let mut hashes = vec![top, parent.hash(m)];
        while parent.id.level < MAX_LEVEL {
            parent = child_at(m, &parent, x, y);
            hashes.push(parent.hash(m));
        }
        hashes
    });
    chains.iter().flatten().fold(0, |sum, hash| rng::mix(sum ^ hash))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::layout::{HALO, N, ROOT, S};
    use crate::worldgen::map;

    /// Points at which the halo of `a` differs from its eastern neighbour `b`.
    fn torn(a: &Tile, b: &Tile) -> usize {
        (0..S).flat_map(|row| (0..=2 * HALO).map(move |column| (row, column))).filter(|&(row, column)| {
            let j = row * S + column;
            let i = j + N;
            // Only the shared line itself has all of its neighbours in both tiles.
            let edge = column == HALO && (HALO..=N + HALO).contains(&row);
            let water = |t: &Tile, i: usize| t.water.get(i).copied().unwrap_or(tile::DRY);
            let canopy = |t: &Tile, i: usize| t.canopy.get(i).copied().unwrap_or(0);
            a.height[i] != b.height[j] || water(a, i) != water(b, j) || edge && (a.ground[i] != b.ground[j] || canopy(a, i) != canopy(b, j))
        }).count()
    }

    /// Neighbours that never see each other agree on every point they share, down to the finest level.
    #[test]
    fn seams() {
        let m = map::open(&std::env::var("OROGEN_ROOT").unwrap_or(".".into())).unwrap();
        let root = tile(&m, tile::TOP, None);
        // Through the shapes and the fine survey the edge must lie closer than half a coarse tile.
        let fine = [[-51.0033, -73.0109], [-24.7255, 15.5285], [22.159, -159.665], [27.863, 86.861]];
        let places = [PROBES.as_slice(), &fine].concat();
        let gaps = par::map(places.len(), |k| {
            let level = if k < PROBES.len() { DRAINED } else { 16 };
            let side = ROOT / (1u64 << level) as f64;
            let [x, y] = m.sheet.place(places[k][0], places[k][1]);
            let x = (x / side).round() * side;
            let beside = |parents: [&Tile; 2]| [child_at(&m, parents[0], x - 0.125, y), child_at(&m, parents[1], x + 0.125, y)];
            let (mut pair, mut count) = (beside([&root, &root]), 0);
            loop {
                let [west, east] = &pair;
                if west.id.level >= DRAINED && west.id != east.id { count += torn(west, east) }
                if west.id.level == MAX_LEVEL { return count }
                pair = beside([west, east]);
            }
        });
        assert_eq!(gaps, vec![0; places.len()]);
    }
}
