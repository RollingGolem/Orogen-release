//! Folds that meet at different angles, higher where the ground is rougher.
use super::{FOLD, JOINT, ROCK, WARP};
use crate::catalog::simd::W;
use crate::worldgen::{noise, spatial::Points, tile::Id};
use std::array::from_fn;

/// Metres that the ground of a tile rises where it stands off its surroundings by `rough` metres at twice this scale. The steep rise to a spine.
pub fn uplift(id: Id, at: &Points, rough: W) -> W {
    let (level, [c, s]) = (id.level as u64, [0.8, 0.6]);
    // Cells are powers of two, so this divides exactly.
    let cells = 1.0 / id.cell();
    let u: [f64; 8] = from_fn(|k| (c * at.x[k] + s * at.y[k]) * cells);
    let v: [f64; 8] = from_fn(|k| (c * at.y[k] - s * at.x[k]) * cells);
    let bend = noise::each(WARP + level, |k| [u[k] / 9.5, v[k] / 8.0]).array().map(|b| b as f64 - 0.5);
    let broad = 2.0 * noise::each(FOLD + level, |k| [u[k] / 6.8, v[k] / 4.3 + 0.9 * bend[k]]) - 1.0;
    let cross = 2.0 * noise::each(JOINT + level, |k| [v[k] / 3.7, u[k] / 3.1 - 0.5 * bend[k]]) - 1.0;
    let ridge = (1.0 - (broad + 0.27 * cross).abs()).atleast(0.0);
    let rock = noise::each(ROCK, |k| [at.x[k] / 3400.0, at.y[k] / 2700.0]);
    let hill = broad + 0.48 * cross;
    let spine = 1.7 * ridge * ridge + 0.45 * cross - 0.48;
    rough * (0.68 + 0.64 * rock) * (hill + rough.ramp(1.5, 6.0) * (spine - hill))
}
