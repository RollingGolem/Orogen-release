//! Planar geometry, a compact, ordered index of overlapping bounds, and strokes along segments.
use super::tile::{self, Id};
use crate::catalog::layout::{HALO, S};
use crate::catalog::simd::{M, W};
use std::array::from_fn;

#[inline(always)]
pub fn dist2(a: [f64; 2], b: [f64; 2]) -> f64 { let (x, y) = (a[0] - b[0], a[1] - b[1]); x * x + y * y }

pub fn heading(a: [f64; 2], b: [f64; 2]) -> [f32; 2] {
    let length = dist2(a, b).sqrt().max(1e-9);
    [((b[0] - a[0]) / length) as f32, ((b[1] - a[1]) / length) as f32]
}

/// Eight points in world metres.
#[derive(Clone, Copy, Default)]
pub struct Points { pub x: [f64; 8], pub y: [f64; 8] }

/// An axis-aligned box in world metres.
#[derive(Clone, Copy)]
pub struct Bounds { pub low: [f64; 2], pub high: [f64; 2] }

/// The box around a segment, grown by `radius`.
#[inline]
pub fn around(a: [f64; 2], b: [f64; 2], radius: f64) -> Bounds {
    Bounds { low: [a[0].min(b[0]) - radius, a[1].min(b[1]) - radius], high: [a[0].max(b[0]) + radius, a[1].max(b[1]) + radius] }
}

impl Bounds {
    /// Whether the box around a segment meets this one.
    #[inline]
    pub fn overlaps(&self, a: [f64; 2], b: [f64; 2]) -> bool { (0..2).all(|k| a[k].max(b[k]) >= self.low[k] && a[k].min(b[k]) <= self.high[k]) }
}

#[derive(Clone, Copy)]
pub struct Segment { start: [f64; 2], delta: [f64; 2], inverse: f64 }

pub fn segment(a: [f64; 2], b: [f64; 2]) -> Segment {
    let square = dist2(a, b);
    Segment { start: a, delta: [b[0] - a[0], b[1] - a[1]], inverse: if square > 1e-12 { 1.0 / square } else { 0.0 } }
}

/// The point of a segment closest to another: its squared distance and its fraction along the segment.
#[derive(Clone, Copy)]
pub struct Projection { pub squared: f64, pub fraction: f64 }

impl Segment {
    pub fn is_point(&self) -> bool { self.inverse == 0.0 }

    #[inline(always)]
    pub fn project(&self, x: f64, y: f64) -> Projection {
        let (dx, dy) = (x - self.start[0], y - self.start[1]);
        let fraction = ((dx * self.delta[0] + dy * self.delta[1]) * self.inverse).clamp(0.0, 1.0);
        let (u, v) = (dx - fraction * self.delta[0], dy - fraction * self.delta[1]);
        Projection { squared: u * u + v * v, fraction }
    }

    /// `project` at eight points: the squared distances and the fractions.
    #[inline(always)]
    pub fn projections(&self, at: &Points) -> ([f64; 8], [f64; 8]) {
        let p: [Projection; 8] = from_fn(|k| self.project(at.x[k], at.y[k]));
        (p.map(|p| p.squared), p.map(|p| p.fraction))
    }
}

/// The numbers below a limit.
#[inline(always)]
pub fn below(a: [f64; 8], limit: f64) -> M { M::of(a.map(|a| a < limit)) }

#[inline(always)]
pub fn roots(squares: [f64; 8]) -> W { W::each(|k| squares[k].sqrt() as f32) }

/// The items over each cell of a square grid, in the order they were given.
pub struct Grid { origin: [f64; 2], inverse: f64, side: usize, offsets: Vec<u32>, items: Vec<u32> }

pub fn grid(origin: [f64; 2], size: f64, side: usize, bounds: &[Bounds]) -> Grid {
    let mut g = Grid { origin, inverse: 1.0 / size, side, offsets: vec![0; side * side + 1], items: Vec::new() };
    let covered = Bounds { low: origin, high: origin.map(|o| o + side as f64 * size) };
    let met = (0..).zip(bounds).filter(|(_, b)| covered.overlaps(b.low, b.high));
    let spans: Vec<_> = met.map(|(i, b)| (i, g.coordinates(b.low), g.coordinates(b.high))).collect();
    for (_, low, high) in &spans {
        for row in low[1]..=high[1] { for count in &mut g.offsets[row * side + low[0]..=row * side + high[0]] { *count += 1 } }
    }
    let mut total = 0;
    for offset in &mut g.offsets { total += *offset; *offset = total }
    g.items = vec![0; total as usize];
    // Filled backwards, cumulative ends turn into starts and items stay in order.
    for (i, low, high) in spans.iter().rev() {
        for row in low[1]..=high[1] {
            for offset in &mut g.offsets[row * side + low[0]..=row * side + high[0]] { *offset -= 1; g.items[*offset as usize] = *i }
        }
    }
    g
}

impl Grid {
    #[inline(always)]
    fn coordinates(&self, p: [f64; 2]) -> [usize; 2] { from_fn(|k| (((p[k] - self.origin[k]) * self.inverse).floor() as usize).min(self.side - 1)) }
    #[inline]
    pub fn cell(&self, column: usize, row: usize) -> &[u32] {
        let i = row * self.side + column;
        &self.items[self.offsets[i] as usize..self.offsets[i + 1] as usize]
    }
    #[inline]
    pub fn at(&self, x: f64, y: f64) -> &[u32] { let [column, row] = self.coordinates([x, y]); self.cell(column, row) }
}

/// Half the width of a stream, widened to the one cell that a raster needs to draw it.
#[inline(always)]
pub fn half_width(width: f32, cell: f32) -> f32 { (width * 0.5).max(cell) }

/// A segment and the distance in metres within which it changes the raster.
#[derive(Clone, Copy)]
pub struct Footprint { pub a: [f64; 2], pub b: [f64; 2], pub radius: f32 }

/// Eight samples of a row under a piece: fractions along it, metres from it, current values, where they lie and the flat
/// index of the first.
pub struct Stroke { pub fraction: W, pub distance: W, pub value: W, pub at: Points, pub index: usize }

/// Pieces to stroke across a tile's raster, found by the block of samples under them. With widths a sample belongs to the piece that is nearest by its own,
/// and past the end of one to the next, and else to the one that changes it most. Where they `join`, brooks come after their river and find what it left.
pub struct Strokes { id: Id, pub widths: Vec<f32>, pub join: bool, pieces: Vec<(Segment, f64)>, grid: Grid }

pub const BLOCK: usize = 8;
pub const SIDE: usize = S.div_ceil(BLOCK);
/// Samples in the bands of whole blocks that `Strokes::draw` takes.
pub const BAND: usize = 2 * BLOCK * S;

pub fn strokes(id: Id, prints: Vec<Footprint>) -> Strokes {
    let boxes: Vec<_> = prints.iter().map(|p| around(p.a, p.b, p.radius as f64)).collect();
    let pieces = prints.iter().map(|p| (segment(p.a, p.b), p.radius as f64)).collect();
    Strokes { id, widths: Vec::new(), join: false, pieces, grid: grid(id.halo_origin(), BLOCK as f64 * id.cell(), SIDE, &boxes) }
}

impl Strokes {
    /// Change a raster of thousandths, or its part from the start of a block row at sample `first`. Ties go to the first piece. `shape` gets a piece's
    /// index, and samples beyond its reach whose results do not count.
    #[inline]
    pub fn draw(&self, first: usize, raster: &mut [i32], shape: impl Fn(usize, &Stroke) -> W) {
        let (top, rows) = (first / S, raster.len() / S);
        // From the middle of a block to its corner samples, and a little more.
        let corner = 0.7072 * (BLOCK - 1) as f64 * self.id.cell();
        let mut near = Vec::new();
        for cell in 0..rows.div_ceil(BLOCK) * SIDE {
            let (left, bottom) = (cell % SIDE * BLOCK, cell / SIDE * BLOCK);
            let ends = [self.id.point(left, top + bottom, HALO), self.id.point(left + BLOCK - 1, top + bottom + BLOCK - 1, HALO)];
            let middle = [0.5 * (ends[0][0] + ends[1][0]), 0.5 * (ends[0][1] + ends[1][1])];
            near.clear();
            near.extend(self.grid.cell(cell % SIDE, top / BLOCK + cell / SIDE).iter().map(|&c| c as usize).filter(|&c| {
                let (segment, radius) = &self.pieces[c];
                let far = radius + corner;
                segment.project(middle[0], middle[1]).squared < far * far
            }));
            if near.is_empty() { continue }
            let widest = if self.join { near.iter().fold(0.0f32, |w, &c| w.max(self.widths[c])) } else { 0.0 };
            for row in bottom..rows.min(bottom + BLOCK) {
                let (at, here) = (self.id.points(left, top + row, HALO), row * S + left);
                let value = tile::eight(raster, here);
                let mut strongest = value;
                for brooks in [false, true] {
                    if brooks && widest == 0.0 { break }
                    let (found, mut best) = (strongest, W::ZERO);
                    for &c in &near {
                        if widest > 0.0 && (self.widths[c] < 0.25 * widest) != brooks { continue }
                        let (segment, radius) = &self.pieces[c];
                        let (squared, fraction) = segment.projections(&at);
                        let reached = below(squared, radius * radius);
                        if !reached.any() { continue }
                        let stroke = Stroke { fraction: W::each(|k| fraction[k] as f32), distance: roots(squared), value: found, at, index: first + here };
                        let changed = shape(c, &stroke);
                        let merit = match self.widths.get(c) {
                            None => (changed - found).abs(),
                            Some(&w) => w / (w + stroke.distance + stroke.fraction.lt(1.0).pick(W::ZERO, W::all(1e-3))),
                        };
                        let better = reached & merit.gt(best);
                        strongest = better.pick(changed, strongest);
                        best = better.pick(merit, best);
                    }
                }
                let changed = !strongest.is(value);
                if !changed.any() { continue }
                let after = tile::mms(strongest);
                for k in 0..BLOCK.min(S - left) { if changed.lane(k) { raster[here + k] = after[k] } }
            }
        }
    }
}
