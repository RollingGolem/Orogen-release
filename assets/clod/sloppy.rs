//! Simplifies a group without regard for its topology: every vertex goes to the best one in its cell of a grid.
use super::simplify::*;

/// It looks worse than its error.
const WORSE: f32 = 2.0;

/// The triangles that are left of a group, and their error.
pub fn simplify(group: &Patch, target: usize) -> (Vec<[Local; 3]>, f32) {
    let corners = group.triangles.as_flattened();
    // The cell of each corner. Every held one has its own.
    let cells = |grid: i32| -> Vec<u32> {
        let scale = (grid - 1) as f32;
        corners.iter().enumerate().map(|(i, &v)| {
            if group.held[v] { return 1 << 30 | i as u32 }
            let [x, y, z] = group.points[v].xyz().map(|x| (x * scale + 0.5) as u32);
            x << 20 | y << 10 | z
        }).collect()
    };
    let whole = |&&[a, b, c]: &&[u32; 3]| a != b && a != c && b != c;
    let count = |grid| cells(grid).as_chunks().0.iter().filter(whole).count();

    // The finest grid that leaves few enough triangles, by interpolation and then by halving.
    let goal = target / 3;
    let (mut low, mut high) = ((1, count(1)), (1025, group.triangles.len()));
    let mut guess = ((target / 6) as f32).sqrt() + 0.5;
    for pass in 0..15 {
        if low.1 >= goal || high.0 - low.0 <= 1 { break }
        let grid = if pass < 6 { guess as i32 } else { (low.0 + high.0) / 2 }.clamp(low.0 + 1, high.0 - 1);
        let own = (grid, count(grid));
        guess = 0.5 + crossing(goal as f32, [low, own, high].map(|(x, y): (i32, usize)| (x as f32, y as f32)));
        *(if own.1 <= goal { &mut low } else { &mut high }) = own;
    }
    if low.1 == 0 { return (vec![], group.extent * WORSE) }

    let mut cells = cells(low.0);
    let mut sorted: Vec<(u32, u32)> = cells.iter().copied().zip(0..).collect();
    sorted.sort_unstable();
    let cell: Vec<&[(u32, u32)]> = sorted.chunk_by(|a, b| a.0 == b.0).collect();
    for (c, corners) in (0..).zip(&cell) { for &(_, i) in *corners { cells[i as usize] = c } }
    let mut quadrics = vec![Quadric::default(); cell.len()];
    let cells = cells.as_chunks().0;
    for (t, c) in group.triangles.iter().zip(cells) {
        let own = c[0] == c[1] && c[0] == c[2];
        let q = Quadric::triangle(t.map(|v| group.points[v]), if own { 3.0 } else { 1.0 });
        for &c in &c[..if own { 1 } else { 3 }] { quadrics[c as usize].add(&q) }
    }
    for q in &mut quadrics { q.settle() }
    let mut worst: f32 = 0.0;
    let best: Vec<u32> = cell.iter().zip(&quadrics).map(|(cell, q)| {
        let errors = cell.iter().map(|&(_, i)| (q.error(group.points[corners[i as usize]]), i));
        let (error, i) = errors.reduce(|a, b| if a.0 > b.0 { b } else { a }).unwrap();
        worst = worst.max(error);
        i
    }).collect();
    let bits = cells.len().next_power_of_two().trailing_zeros() + 1;
    let mut seen = vec![u64::MAX; 1 << bits];
    let left = cells.iter().filter(whole).filter_map(|t| {
        let mut t = t.map(|c| best[c as usize]);
        let least = (0..3).min_by_key(|&k| t[k]).unwrap();
        t.rotate_left(least);
        let key = t.iter().fold(0, |key, &i| key << 21 | i as u64);
        let mut k = (key.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> (64 - bits)) as usize;
        while seen[k] != key && seen[k] != u64::MAX { k = (k + 1) % seen.len() }
        (std::mem::replace(&mut seen[k], key) != key).then(|| t.map(|i| corners[i as usize]))
    }).collect();
    (left, worst.sqrt() * group.extent * WORSE)
}

/// Where a curve through three points reaches `y`, after Van Sandt, Chronis and Patel (2019).
fn crossing(y: f32, [(x0, y0), (x1, y1), (x2, y2)]: [(f32, f32); 3]) -> f32 {
    let rise = (y1 - y) * (x1 - x2) * (x1 - x0) * (y2 - y0);
    let run = (y2 - y) * (x1 - x2) * (y0 - y1) + (y0 - y) * (x1 - x0) * (y1 - y2);
    x1 + if run == 0.0 { 0.0 } else { rise / run }
}
