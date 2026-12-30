//! Runoff cuts gullies into fresh relief. One pass reaches `STEPS` + 1 cells, which the rim of a tile has room for.
use super::{MARGIN, RESISTANCE, W as SIDE};
use crate::catalog::par;
use crate::catalog::simd::{I, W};
use crate::worldgen::{noise, tile::Id};
use std::array::from_fn;

const STEPS: usize = 5;

/// Runoff from this many cells cuts at half its full strength through rock of unit resistance.
const HALF_FLOW: f32 = 4.65;
/// Millimetres of fall per metre of cell that unit rock holds before it slumps.
const REPOSE: f32 = 820.0;
/// Share of each cell's difference from its neighbours that creep and slumping level in a pass.
const CREEP: f32 = 0.36;
const DIAGONAL: f32 = 0.707_106_77;

/// From a cell to itself and then to each of its ring.
const COURSES: [isize; 9] = { let w = SIDE as isize; [0, -1, 1, -w, w, -w - 1, 1 - w, w - 1, w + 1] };

/// The first cells of the vectors that cover the inside of a tile. The last ones of each row overlap.
fn inside() -> impl Iterator<Item = usize> { (1..SIDE - 1).flat_map(|row| (0..(SIDE - 2).div_ceil(8)).map(move |b| row * SIDE + (1 + 8 * b).min(SIDE - 9))) }

/// How well the rock holds.
fn resistance(id: Id) -> Vec<f32> {
    let mut out = vec![0.0; SIDE * SIDE];
    let band = par::band(SIDE * SIDE, SIDE);
    // Cells are powers of two, so this divides exactly.
    let cells = 1.0 / id.cell();
    par::chunks(&mut out, band, |b, out| for (k, out) in out.chunks_exact_mut(SIDE).enumerate() {
        for (block, out) in out.chunks_mut(8).enumerate() {
            let at = id.points(8 * block, b * band / SIDE + k, MARGIN);
            let (x, y) = (at.x.map(|x| x * cells), at.y.map(|y| y * cells));
            let rock = noise::each(RESISTANCE + id.level as u64, |k| [(x[k] - y[k] * 0.47) / 12.0, (y[k] + x[k] * 0.47) / 7.0]);
            out.copy_from_slice(&(0.66 + 0.68 * rock).array()[..out.len()]);
        }
    });
    out
}

/// Cuts and levels land, some of which lies `low`, below the sea. Nothing runs off `sand`.
pub fn carve(height: &mut Vec<i32>, low: &[u8], sand: &[f32], id: Id) {
    let (cell, resistance, (course, grade)) = (id.cell() as f32, resistance(id), descend(height));
    let area = runoff(&course);
    let mut worn = height.clone();
    for i in inside() {
        let at = |k: isize| I::load(&height[i.wrapping_add_signed(k)..]);
        let (z, fall, rock) = (at(0), W::load(&grade[i..]), W::load(&resistance[i..]));
        let below = W::each(|k| grade[(i + k).wrapping_add_signed(COURSES[course[i + k] as usize])]);
        let flow = W::each(|k| area[i + k] as f32).sqrt();
        let q = flow / (HALF_FLOW * rock + flow);
        let incision = q * (fall + q * below);
        let excess = (fall - REPOSE * cell * rock).atleast(0.0);
        let mean = (at(COURSES[1]) + at(COURSES[2]) + at(COURSES[3]) + at(COURSES[4]) - z.shl::<2>()).float() * 0.25;
        let firm = if sand.is_empty() { W::all(1.0) } else { 1.0 - W::load(&sand[i..]) };
        let change = I::of((firm * (CREEP * (mean - excess) - incision)).array().map(|c| c.round() as i32));
        let least = z.gt(I::ZERO).choose(I::all(1), I::all(i32::MIN));
        let land = if low.is_empty() { z } else { z.max(I::of(from_fn(|k| low[i + k] as i32))) };
        land.gt(I::ZERO).choose((z + change).max(least), z).store(&mut worn[i..]);
    }
    *height = worn;
}

/// The runoff through each cell. Every cell sends one unit at most `STEPS` cells down, so all that can reach one fits a byte.
fn runoff(course: &[u8]) -> Vec<u8> {
    let mut area = vec![1u8; SIDE * SIDE];
    let mut next = area.clone();
    // One local unit plus the upstream catchments from the preceding step.
    for _ in 0..STEPS {
        for row in 1..SIDE - 1 {
            let first = row * SIDE + 1;
            let own = &mut next[first..first + SIDE - 2];
            own.fill(1);
            for k in 1..9 {
                let from = first.wrapping_add_signed(-COURSES[k]);
                let (course, area) = (&course[from..][..SIDE - 2], &area[from..][..SIDE - 2]);
                for ((sum, &course), &area) in own.iter_mut().zip(course).zip(area) { *sum += if course == k as u8 { area } else { 0 } }
            }
        }
        std::mem::swap(&mut area, &mut next);
    }
    area
}

/// Where runoff leaves each cell, among the `COURSES`, and how steeply: the steepest ways down, including the longer diagonal ones.
fn descend(height: &[i32]) -> (Vec<u8>, Vec<f32>) {
    let mut out = (vec![0; SIDE * SIDE], vec![0.0; SIDE * SIDE]);
    for i in inside() {
        let (z, mut steepest, mut course) = (I::load(&height[i..]), W::ZERO, I::ZERO);
        for k in 1..9 {
            let fall = (z - I::load(&height[i.wrapping_add_signed(COURSES[k])..])).float();
            let grade = if k <= 4 { fall } else { fall * DIAGONAL };
            let steeper = grade.gt(steepest);
            (steepest, course) = (steeper.pick(grade, steepest), steeper.choose(I::all(k as i32), course));
        }
        out.0[i..i + 8].copy_from_slice(&course.array().map(|c| c as u8));
        steepest.store(&mut out.1[i..]);
    }
    out
}
