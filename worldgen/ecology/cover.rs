//! Terrain material weights and the distant forest layer.
use super::habitat::{self, Grounds, Habitat};
use super::Bank;
use crate::catalog::{layout::{field, CAP_SHIFT, HALO, MINERAL_BITS, S}, par, simd::W};
use crate::worldgen::{map::Map, shores, spatial::{self, BLOCK, SIDE}, tile::{self, Id, Tile}};

/// Whether a tile's snow lies where its parent has it.
pub fn settled(id: Id) -> bool { id.cell() <= 4.0 }

/// Snow lying on a parent's lattice, in thousandths. Empty where none does.
pub fn snowfield(parent: &Tile) -> Vec<i32> {
    let share = |&g: &u32| field(g, 2 * MINERAL_BITS, MINERAL_BITS);
    if parent.ground.iter().all(|g| share(g) == 0) { return Vec::new() }
    parent.ground.iter().map(|g| (share(g) * 1000 / ((1 << MINERAL_BITS) - 1)) as i32).collect()
}

/// Bank moisture at each sample, in thousandths.
fn stream_cover(id: Id, streams: &[Bank]) -> Vec<i32> {
    let wet: Vec<&Bank> = streams.iter().filter(|s| s.wetness > 0.0).collect();
    if wet.is_empty() { return Vec::new() }
    let boxes: Vec<_> = wet.iter().map(|s| s.bounds(0.0)).collect();
    let mut banks = vec![0; S * S];
    let width = BLOCK as f64 * id.cell();
    let grid = spatial::grid(id.halo_origin(), width, SIDE, &boxes);
    let mut active = Vec::new();
    for place in 0..SIDE * SIDE {
        let (left, bottom) = (place % SIDE * BLOCK, place / SIDE * BLOCK);
        let candidates = grid.cell(place % SIDE, place / SIDE);
        if candidates.is_empty() { continue }
        // A wide channel can put dozens of segments over one block. Bound each one's moisture by the distance to the block's enclosing disc.
        let centre = id.point(left + BLOCK / 2, bottom + BLOCK / 2, HALO);
        let radius = width * 0.5f64.sqrt();
        let mut floor = 0.0f32;
        active.clear();
        for &i in candidates {
            let bank = wet[i as usize];
            let distance = bank.segment.project(centre[0], centre[1]).squared.sqrt();
            let [least, most] = [distance + radius, distance - radius].map(|d| bank.moisture(W::all(d as f32)).first());
            floor = floor.max(least);
            if most > floor { active.push((bank, most)) }
        }
        active.retain(|a| a.1 > floor);
        for j in bottom..S.min(bottom + BLOCK) {
            let at = id.points(left, j, HALO);
            let moisture = active.iter().fold(W::all(floor), |m, (bank, _)| m.max(bank.moisture(spatial::roots(bank.segment.projections(&at).0))));
            for (out, m) in banks[j * S + left..(j + 1) * S].iter_mut().zip(tile::mms(moisture)) { *out = m }
        }
    }
    banks
}

#[derive(Default)]
pub struct Cover {
    pub ground: Vec<u32>,
    /// Tree cover out of 255 below tree height in quarter metres. Empty without trees or with planted ones.
    pub canopy: Vec<u16>,
}

pub fn cover(t: &Tile, world: &Map, streams: &[Bank], snow: &[i32]) -> Cover {
    let (id, cell) = (t.id, t.id.cell() as f32);
    let (banks, settled, distant) = (stream_cover(id, streams), settled(id), id.level < super::OVERSTORY.level);
    let shadeward = habitat::shadeward(world, id);
    let (mut ground, mut canopy) = (vec![0; S * S], vec![0; S * S]);
    let band = par::band(S * S, S);
    let mut bands: Vec<_> = ground.chunks_mut(band).zip(canopy.chunks_mut(band)).collect();
    par::chunks(&mut bands, 1, |b, out| {
        let mut patch = world.patch(id);
        let (ground, canopy) = &mut out[0];
        // Down the columns, for those next to each other lie in the same pixels of the map.
        for left in (0..S).step_by(BLOCK) {
            for (k, (ground, canopy)) in ground.chunks_mut(S).zip(canopy.chunks_mut(S)).enumerate() {
                let row = b * band / S + k;
                let first = row * S + left;
                let h = Habitat::new(&mut patch, Grounds {
                    at: id.points(left, row, HALO), elevation: tile::eight(&t.height, first), water: tile::levels(&t.water, first),
                    form: habitat::landforms(&t.height, left, row, cell, &shadeward), banks: tile::eight(&banks, first), spray: shores::eight(&t.salt, first),
                    rocky: shores::eight(&t.rocky, first),
                    snow: settled.then(|| tile::eight(snow, first)),
                });
                for (out, texel) in ground[left..].iter_mut().zip(h.materials()) { *out = texel }
                if !distant || !h.wooded().gt(0.0).any() { continue }

                let h = h.woods();
                let (cover, height) = ((h.cover * 255.0).array(), (h.height * (0.78 + 0.22 * h.cover) * 4.0).array());
                for (out, (cover, height)) in canopy[left..].iter_mut().zip(cover.into_iter().zip(height)) {
                    if cover >= 1.0 { *out = cover as u16 | (height as u16) << 8 }
                }
            }
        }
    });
    if canopy.iter().all(|&c| c == 0) { canopy = Vec::new() }
    for (word, &cap) in ground.iter_mut().zip(&t.cap) { *word |= (cap as u32) << CAP_SHIFT }
    Cover { ground, canopy }
}
