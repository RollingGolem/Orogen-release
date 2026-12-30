//! Coarse cells smear a cliff into a slope. Where ground grows finer it is drawn from both sides towards its steepest line, so that the wall stands
//! again. The numbers are those that bring 33 places, whose ground is known to a metre, nearest to their true shares of steep ground.
use crate::catalog::simd::{I, W};

/// The grades from which ground begins to be a wall, and is one.
const WALL: [f32; 2] = [0.45, 0.8];
/// The share of its grade that a wall gains over a cell, from which its edge begins to be drawn, and wholly is.
const EDGE: [f32; 2] = [0.1, 0.5];
/// The grades from which a wall begins to be steep enough, and is.
const SHEER: [f32; 2] = [3.0, 6.0];
/// The finest cells whose walls are drawn.
pub const FINEST: f64 = 4.0;
/// Samples that the ground is known beyond those which are drawn.
pub const RIM: usize = 2;

/// Draws ground, `width` samples to a side, by up to a cell, but for so much of it as lies under `sand`.
pub fn stand(height: &mut [i32], width: usize, cell: f32, sand: &[f32]) {
    let mut grade = vec![0.0; width * width];
    let mut any = false;
    // The first samples of the vectors that cover a row but for so many at its ends. The last ones overlap.
    let blocks = |rim: usize| (0..(width - 2 * rim).div_ceil(8)).map(move |b| (rim + 8 * b).min(width - rim - 8));
    let inside = |rim: usize| (rim..width - rim).flat_map(move |row| blocks(rim).map(move |first| row * width + first));
    for i in inside(1) {
        let rise = |step: usize| (I::load(&height[i + step..]) - I::load(&height[i - step..])).float();
        let (east, north) = (rise(1), rise(width));
        let steep = 0.5e-3 / cell * (east * east + north * north).sqrt();
        any |= steep.gt(WALL[0]).any();
        steep.store(&mut grade[i..]);
    }
    if !any { return }
    let ground = height.to_vec();
    for i in inside(RIM) {
        let at = |k: usize| W::load(&grade[k..]);
        let most = [i - width, i, i + width].iter().fold(W::all(1e-9), |most, &k| most.max(at(k - 1)).max(at(k)).max(at(k + 1)));
        let firm = if sand.is_empty() { W::all(1.0) } else { 1.0 - W::load(&sand[i..]) };
        let wall = firm * most.ramp(WALL[0], WALL[1]) * most.ramp(SHEER[1], SHEER[0]);
        if !wall.gt(0.0).any() { continue }
        let (x, y) = (0.5 * (at(i - 1) - at(i + 1)), 0.5 * (at(i - width) - at(i + width)));
        let gain = (x * x + y * y).sqrt() + 1e-9;
        let pull = wall * (gain / most).ramp(EDGE[0], EDGE[1]) / gain;
        let (x, y) = ((pull * x).array(), (pull * y).array());
        for k in 0..8 {
            if x[k] == 0.0 && y[k] == 0.0 { continue }
            let here = i + k;
            let beside = if x[k] < 0.0 { here - 1 } else { here + 1 };
            let (across, corner) = if y[k] < 0.0 { (here - width, beside - width) } else { (here + width, beside + width) };
            let (u, v) = (x[k].abs(), y[k].abs());
            let rise = |to: usize| (ground[to] - ground[here]) as f32;
            height[here] = ground[here] + (rise(beside) * (u * (1.0 - v)) + rise(across) * (v * (1.0 - u)) + rise(corner) * (u * v)).round() as i32;
        }
    }
}
