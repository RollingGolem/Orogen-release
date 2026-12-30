//! Packs a tile's heights and streams into terrain texture layers.
use crate::catalog::{math::m64::hypot, passes::{FLOW, FLOW_CELLS, FLOW_REACH, FLOW_SPEED}};
use crate::worldgen::{falls, noise, stream::TRICKLE, tile::{self, Tile}};

/// Even a dry tile must overwrite the previous occupant's flow.
pub const STILL: [u16; 4] = [32768, 32768, 65535, 0];

/// Empty until packed, and once uploaded.
#[derive(Default)]
pub struct Rasters {
    /// Ground and level of the water in millimetres, as `Tile` holds them.
    pub heights: Vec<[i32; 2]>,
    pub flow: Vec<[u16; 4]>,
    /// The cover of a tile that does not keep its own.
    pub ground: Vec<u32>,
}

pub fn pack(t: &Tile) -> Rasters {
    let heights = if t.water.is_empty() { t.height.iter().map(|h| [*h, tile::DRY]).collect() }
        else { t.height.iter().zip(&t.water).map(|(h, w)| [*h, *w]).collect() };
    Rasters { heights, flow: flow(t), ground: vec![] }
}

/// Points in order, to be looked up by their bits. Both signs of zero name the same point.
fn sorted(points: impl Iterator<Item = [f64; 2]>) -> Vec<[u64; 2]> { let mut out: Vec<_> = points.map(bits).collect(); out.sort_unstable(); out }
fn bits(p: [f64; 2]) -> [u64; 2] { p.map(|v| (v + 0.0).to_bits()) }

#[inline(always)]
fn unorm(v: f32) -> u16 { (v.clamp(0.0, 1.0) * 65535.0).round() as u16 }

/// The root of so many texels as a share of the reach, with their sign: fine steps for a brook, and room for the widest river.
#[inline(always)]
fn root(texels: f64) -> f32 {
    let share = (texels.abs() / FLOW_REACH as f64).sqrt() as f32;
    if texels < 0.0 { -share } else { share }
}

const RAGGED: u64 = 0x5241_4747;

fn flow(t: &Tile) -> Vec<[u16; 4]> {
    let (cell, origin) = (t.id.cell(), t.id.origin());
    let texel = FLOW_CELLS as f64 * cell;
    let shown = || t.streams.iter().filter(|s| s.flow >= TRICKLE && s.width() as f64 >= cell / 32.0 && s.a != s.b);
    let (starts, ends) = (sorted(shown().map(|s| s.a)), sorted(shown().map(|s| s.b)));
    if starts.is_empty() && t.falls.is_empty() { return vec![] }
    let mut nearest = vec![f32::MAX; FLOW * FLOW];
    let mut out = vec![STILL; FLOW * FLOW];
    // Where texels lie along an axis, and those within reach of a segment that spans `a` to `b` metres from the tile's corner.
    let place = |axis: usize, k: usize| origin[axis] + (k as f64 - 0.5) * texel;
    let span = |a: f64, b: f64, reach: f64| {
        let (first, last) = (((a.min(b) - reach) / texel).floor().max(-1.0), ((a.max(b) + reach) / texel).ceil());
        (first as i64 + 1) as usize..((last + 1.0).max(0.0) as usize).min(FLOW)
    };
    for s in shown() {
        // A source or mouth joins no other drawn segment at that end.
        let (source, mouth) = (ends.binary_search(&bits(s.a)).is_err(), starts.binary_search(&bits(s.b)).is_err());
        let (dx, dy) = (s.b[0] - s.a[0], s.b[1] - s.a[1]);
        let square = dx * dx + dy * dy;
        let length = square.sqrt();
        let slope = ((s.level[0] - s.level[1]) / length as f32).clamp(0.0, 1.0);
        let speed = 1.0 + 6.0 * slope.sqrt();
        let [vx, vy] = [dx, dy].map(|d| (d / length) as f32 * speed / (2.0 * FLOW_SPEED));
        let half_width = s.width() as f64 / 2.0;
        let width = unorm(root(half_width / texel).min(0.98));
        let reach = half_width + 3.0 * texel;
        let columns = span(s.a[0] - origin[0], s.b[0] - origin[0], reach);
        for row in span(s.a[1] - origin[1], s.b[1] - origin[1], reach) {
            let y = place(1, row) - s.a[1];
            for column in columns.clone() {
                let x = place(0, column) - s.a[0];
                let f = ((x * dx + y * dy) / square).clamp(0.0, 1.0);
                let (u, v) = (x - f * dx, y - f * dy);
                let distance = (u * u + v * v).sqrt();
                let bank = distance - half_width;
                // Prefer interior samples. Outside the banks, favour narrow streams.
                let score = (if bank < 0.0 { bank } else { bank + half_width.min(texel) }) as f32;
                let k = row * FLOW + column;
                if score < nearest[k] {
                    let past = f == 1.0 && mouth;
                    let signed = if !(past || f == 0.0 && source) && dx * y - dy * x > 0.0 { -distance } else { distance };
                    // Past its end the current dies away in the water that it has met.
                    let left = if past { (1.0 - distance / half_width).max(0.0) as f32 } else { 1.0 };
                    nearest[k] = score;
                    out[k] = [unorm(vx * left + 0.5), unorm(vy * left + 0.5), unorm(0.5 * root(signed / texel) + 0.5), width];
                }
            }
        }
    }
    if t.falls.is_empty() { return out }
    // Wide water has neither line nor banks, which the full reach tells. About a fall it holds how far the lip is, below zero down the river, and runs from
    // there until its pool has come to rest.
    for (k, out) in out.iter_mut().enumerate() {
        let at = [place(0, k % FLOW), place(1, k / FLOW)];
        let (n, off, leap) = falls::nearest(&t.falls, at, cell);
        if leap == 0.0 { continue }
        let f = &t.falls[n];
        let drop = ((f.level[0] - f.level[1]) * leap) as f64;
        let near = 1.0 + (0.8 + 0.6 * noise::value(RAGGED, at[0] / 45.0, at[1] / 45.0) as f64) * off / (60.0 + 4.0 * drop).min(200.0);
        let speed = if off < 0.0 && near > 0.0 { (drop / 40.0).min(1.0).sqrt() * noise::smoothstep64((near / 0.6).min(1.0)) } else { 0.0 };
        if speed == 0.0 && (off < 0.0 || off > 8.0 * texel || out[3] > 0) { continue }
        // Still water above the lip tells by a trace of speed which way it will leap.
        let (dx, dy) = (f.b[0] - f.a[0], f.b[1] - f.a[1]);
        let share = (6.0 * speed).max(0.05) / (2.0 * FLOW_SPEED as f64 * hypot(dx, dy).max(1e-6));
        *out = [unorm((dy * share) as f32 + 0.5), unorm((-dx * share) as f32 + 0.5), unorm(0.5 * root(off / texel) + 0.5), 65535];
    }
    out
}
