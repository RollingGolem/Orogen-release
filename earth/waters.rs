//! What the waters of the Earth carry, 8 km to a pixel: a picture of MAP x MAP pixels, rows from the south, in the blocks that graphics cards call BC5. Its first
//! channel tells the mud, and the second what else stains the water: tannin above 127, and below that rock flour, the finest that glaciers grind. `carriedAt` in
//! engine/shaders/water.slang reads them.
//!
//! * Every pixel gives its runoff mud by slope, relief, rock, plants, drought and frost, fitted to sixty rivers as they ran before dams, and tannin where the
//!   land is level and wet and its woods are sour. Glaciers give silt and flour, and the soft beds that a great range has shed before it give mud.
//! * The greatest river of each hands its water on to the next one, mixed with what comes in on the way, and to its arms.
//! * A lake mixes all that comes to it. The longer its water stays, the more mud sinks, flour clots and tannin bleaches. The wind stirs up the floor of shallow
//!   lakes, and the melt of ice that ends in one spreads far.
//! * From the mouths all of it drifts along the coast, which lies to its right in the north and to its left in the south, and settles where it gets deep.
use super::{grid::{self, Past}, ground::{Earth, GRID}, plains::{Air, CELLS, Part, SIDE, map, rank}, store};
use crate::catalog::{biome, layout::{MAP, PIXEL, ROOT}, par};
use crate::worldgen::{map::AREA, tile::{DRY, SUNK}};
use std::array::from_fn;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// Milligrams of mud in a litre of what runs off sour hills that fall by a twentieth below mountains of 1500 m, and the powers by which slope, drought, those
/// mountains and warmth count. Then how much more of it lies open among the plants of each biome and in each kind of rock.
const MUD: f32 = 250.0;
const STEEP: f32 = 1.2;
const PARCHED: f32 = 0.95;
const HIGH: f32 = 0.75;
const WARM: f32 = 0.37;
const COVER: [f32; biome::COUNT] = [0.4, 1.1, 1.1, 0.7, 0.6, 0.75, 0.7, 3.1, 3.0, 4.5, 1.15, 0.4];
const LOOSE: [f32; 9] = [1.2, 1.0, 1.8, 0.6, 0.8, 1.4, 0.3, 0.3, 0.35];
/// Milligrams of mud in a litre of what runs off those beds, and how many squares of `FEW` they reach before a range.
const SHED: f32 = 130.0;
const BEFORE: usize = 20;
/// How much blue light a metre of the water takes that runs off by biome, off any ground, and besides off level, wet and sour ground, whose rock decides.
const LITTER: [f32; biome::COUNT] = [1.5, 0.0, 0.7, 1.6, 0.7, 0.7, 0.5, 0.5, 0.7, 0.2, 0.8, 0.8];
const PEAT: [f32; biome::COUNT] = [8.0, 0.0, 5.0, 14.0, 6.0, 4.0, 10.0, 0.0, 0.0, 0.0, 3.0, 20.0];
const SOUR: [f32; 9] = [0.4, 1.0, 0.4, 0.2, 0.6, 0.6, 0.8, 0.8, 1.0];
/// Loose ground, sandstone and shale come first of the rocks.
const SOFT: usize = 3;
/// Milligrams of silt in a litre of the water of sheets of ice, the share of it that is flour, and cubic metres a second that they yield along a pixel.
const MELT: f32 = 900.0;
const FLOUR: f32 = 0.2;
const POURS: f32 = 220.0;
/// The shares of mud, flour and tannin that a pixel of plain keeps.
const PLAIN: Load = [0.0013, 0.004, 0.0];
/// Mud sinks nine metres a day in still water. Flour clots and tannin bleaches in so many years, however deep a lake is.
const SINK: f32 = 1e-4;
const CLOTS: f32 = 0.7;
const FADES: f32 = 1.3;
/// Milligrams of mud in a litre that the wind keeps afloat in a shallow lake, and the metres down to which it does.
const STIRRED: f32 = 150.0;
const WAVES: f32 = 12.0;
/// Octaves of mud, of tannin and of flour that the bytes span.
const MUDS: f32 = 13.0;
const STAINS: f32 = 5.0;
const FLOURS: f32 = 9.0;
/// Square metres of a pixel, and seconds of a year.
const SQUARE: f32 = (PIXEL * PIXEL) as f32;
const YEAR: f32 = 31_557_600.0;

/// Milligrams of mud and of flour in a litre, and the share of blue light that its tannin takes from a metre, as an exponent.
type Load = [f32; 3];

/// What ground of 2 km to a sample shows of each pixel: the mean slope of its land over four kilometres, and its mean height in metres. Then which share of it lies
/// under the sea, how many metres of water stand on that, and how many in its lakes.
type Relief = [Vec<f32>; 5];

fn relief(e: &Earth) -> Relief {
    // By squares, for the coarse ground of a tile rests on that of all above it.
    const WIDE: usize = 256;
    const MANY: usize = MAP / WIDE;
    let mut out: Relief = from_fn(|_| vec![0.0; AREA]);
    for (k, found) in par::map(MANY * MANY, |k| square(e, k % MANY * WIDE, k / MANY * WIDE, WIDE)).iter().enumerate() {
        for (n, out) in out.iter_mut().enumerate() { for r in 0..WIDE {
            let to = (k / MANY * WIDE + r) * MAP + k % MANY * WIDE;
            for (o, v) in out[to..][..WIDE].iter_mut().zip(&found[r * WIDE..]) { *o = v[n] }
        } }
    }
    out
}

/// The same for a square of so many pixels a side.
fn square(e: &Earth, x: usize, y: usize, wide: usize) -> Vec<[f32; 5]> {
    let w = 4 * wide + 2;
    let (z, water) = e.afar(6, 4 * x as i32 - 1, 4 * y as i32 - 1, w, w);
    let high = |a: usize| z[a].max(0) as f32;
    (0..wide * wide).map(|k| {
        let (r, c) = (k / wide, k % wide);
        let (mut slope, mut height, mut land, mut wet) = (0.0, 0.0, 0.0, [0f32; 4]);
        for s in 0..16 {
            let a = (4 * r + s / 4 + 1) * w + 4 * c + s % 4 + 1;
            let fresh = water[a] != DRY && water[a] != SUNK;
            // Dry land below the sea is marked, and so is all fresh water. The rest that lies no higher is sea, or beyond the sheet.
            if fresh || water[a] == SUNK || z[a] > 0 {
                let (east, north) = (high(a + 1) - high(a - 1), high(a + w) - high(a - w));
                (slope, height, land) = (slope + (east * east + north * north).sqrt(), height + z[a] as f32, land + 1.0);
            } else { (wet[0], wet[1]) = (wet[0] - z[a] as f32 / 1e3, wet[1] + 1.0) }
            if fresh && water[a] > z[a] { (wet[2], wet[3]) = (wet[2] + water[a] as f32 / 1e3 - z[a] as f32 / 1e3, wet[3] + 1.0) }
        }
        [slope / f32::max(land, 1.0) / 4.096e6, height / f32::max(land, 1.0) / 1e3, wet[1] / 16.0, wet[0] / wet[1].max(1.0), wet[2] / wet[3].max(1.0)]
    }).collect()
}

/// How the sheet lies, told every eighth pixel: the latitude, and how far a step to the west goes east and north on the sheet.
struct Lay([Vec<f32>; 3]);
impl Lay {
    const W: usize = MAP / 8;
    fn new(e: &Earth) -> Lay {
        let all = par::map(Self::W * Self::W, |k| {
            let [x, y] = [k % Self::W, k / Self::W].map(|v| (v as f64 + 0.5) * 8.0 * PIXEL - 0.5 * ROOT);
            let p = e.sheet.at(x, y);
            let [east, north] = p.north();
            [p.latitude() as f32, -north as f32, east as f32]
        });
        Lay(from_fn(|n| all.iter().map(|v| v[n]).collect()))
    }
    fn at(&self, p: usize) -> [f32; 3] {
        let [x, y] = [p % MAP, p / MAP].map(|v| (v as f64 + 0.5) / 8.0 - 0.5);
        from_fn(|n| grid::between(&self.0[n], Self::W, x, y))
    }
}

/// The eight pixels beside one, those of its row and column first. The first and last rows and columns hold nothing.
#[inline(always)]
fn beside(p: usize) -> [usize; 8] { const W: isize = MAP as isize; [-1, 1, -W, W, -W - 1, 1 - W, W - 1, W + 1].map(|d| p.wrapping_add_signed(d) & (AREA - 1)) }
/// The number of which `rank` gives the bits.
fn unrank(r: u32) -> f32 { f32::from_bits(if r >> 31 == 1 { r ^ 1 << 31 } else { !r }) }

/// The shares of mud, flour and tannin that a lake hands on, by the pixels that it covers, how many metres deep, and the flow through it.
fn lasting(area: f32, water: f32, flow: f32) -> Load {
    let years = SQUARE / YEAR * water / flow;
    let flour = (1.0 + years / CLOTS).powi(-2);
    // In what a river crosses within weeks it keeps its mud afloat.
    [flour / (1.0 + SQUARE * SINK * area / flow * years / (years + 0.1)), flour, 1.0 / (1.0 + years / FADES)]
}

/// The picture, from the climate and the greatest rivers (`lines::great`).
pub fn bake(e: &Earth, counted: &[(usize, &Part)], air: Air, great: &[f32]) -> Vec<u8> {
    const SAMPLES: f32 = (CELLS * CELLS) as f32;
    let ([slope, height, under, deep, depth], lay) = par::join(|| relief(e), || Lay::new(e));
    // How many samples of each pixel lie under lakes and rivers.
    let mut ponds = vec![[0u16; 2]; AREA];
    for (key, part) in counted {
        let corner = key / GRID * SIDE * MAP + key % GRID * SIDE;
        for k in 0..SIDE * SIDE { ponds[corner + k / SIDE * MAP + k % SIDE] = [part.count[1][k], part.count[0][k]] }
    }
    let [flow, left] = [0, 3].map(|n| &great[n * AREA..][..AREA]);
    let sheet = |p: usize| air.byte(2, p) & 15 == biome::ICE;
    let lake = |p: usize| ponds[p][0] as f32 / SAMPLES;
    // Of the glaciers the pixel of each, its km², and its height.
    let mut ice = vec![0f32; AREA];
    for g in store::read::<f32>(&e.root, "climate-glaciers").expect("the glaciers").as_chunks::<3>().0 { ice[g[0] as usize] += g[1] * 1e6 / SQUARE }
    let ice = grid::blurred(&ice, MAP, 1.0, [Past::Mirror; 2]);
    let ice = |p: usize| if sheet(p) { 1.0 } else { ice[p].min(1.0) };
    let sea = map(|p| under[p] > 0.3 && lake(p) < 0.5 && !sheet(p));
    let salt = map(|p| sea[p] || under[p] > 0.05 && deep[p] > 40.0);  // Fjords as well.
    drop(under);

    // Of each pixel the m³/s that run off it, and what they carry.
    const FEW: usize = MAP / 4;
    let peaks: Vec<f32> = (0..FEW * FEW).map(|k| height[k / FEW * 4 * MAP + k % FEW * 4]).collect();
    let [peaks, ranges] = [6, BEFORE].map(|r| grid::blurred(&grid::extreme(&peaks, FEW, r, f32::max), FEW, 3.0, [Past::Mirror; 2]));
    let shed: Vec<[f32; 4]> = map(|p| {
        let [x, y] = [p % MAP, p / MAP].map(|v| (v as f64 + 0.5) / 4.0 - 0.5);
        shed(air, p, slope[p], height[p], [&peaks, &ranges].map(|high| grid::between(high, FEW, x, y)), ice(p))
    });
    let (order, to) = downstream(flow, left, &sea, lake);
    // Sheets of ice melt where summers are warm.
    let near = grid::extreme(&map(sheet), MAP, 1, |a, b| a | b);
    let thaw = map(|p| if near[p] { ((air.warmth(4, p) - 1.0) / 4.0).clamp(0.0, 1.0) } else { 0.0 });
    // A lake is one water, and what it carries sinks or fades until it leaves.
    let pond = |p: usize| lake(p) > 0.3 && !salt[p];
    let (body, some) = grid::label(pond, MAP, MAP, true);
    // The pixels that each covers, the metres of water on them, the m³/s that run off about it, its melt, and what its runoff brings.
    let mut whole = vec![[0f64; 7]; some + 1];
    for p in 0..AREA {
        let ([runoff, mud, flour, tannin], w) = (shed[p], &mut whole[body[p] as usize]);
        for (w, v) in w.iter_mut().zip([lake(p), lake(p) * depth[p], runoff, thaw[p], mud * runoff, flour * runoff, tannin * runoff]) { *w += v as f64 }
    }
    let (mut most, mut through): (Vec<f32>, _) = (whole.iter().map(|w| w[2] as f32).collect(), vec![false; some + 1]);
    for &p in &order { let b = body[p as usize] as usize; (most[b], through[b]) = (most[b].max(flow[p as usize]), true) }
    let kept: Vec<Load> = whole.iter().zip(&most).map(|(w, &most)| lasting(w[0] as f32, w[1] as f32, most)).collect();
    // Small ones, which are the deeper the steeper the land, show as clear within their pixels.
    let small = |p: usize| if lake(p) > 0.005 && !pond(p) && !salt[p] { lasting(lake(p), lake(p) * depth[p].max(8.0 + 120.0 * slope[p]), flow[p].max(shed[p][0])) } else {
        [1.0; 3]
    };
    // Ice that ends in a lake melts into it.
    let calved: Vec<f64> = whole.iter().map(|w| POURS as f64 * w[3]).collect();
    let (load, strange, mut mixed) = handed(&order, &to, flow, &shed, &thaw, &slope, &body, &kept, &calved);
    for ((m, w), (k, _)) in mixed.iter_mut().zip(&whole).zip(kept.iter().zip(&through)).filter(|(_, (_, t))| !**t) {
        *m = from_fn(|n| (w[4 + n] / w[2]) as f32 * k[n])
    }
    let mut out: Vec<Load> = map(|p| if pond(p) { mixed[body[p] as usize] } else { let s = small(p); from_fn(|n| shed[p][1 + n].min(2e4) * s[n]) });
    let mut still = map(|p| pond(p) || salt[p]);
    for (&p, _) in order.iter().zip(&strange).filter(|(_, s)| **s) { still[p as usize] = true }
    for (&p, load) in order.iter().zip(&load) { let p = p as usize; if !still[p] { let s = small(p); out[p] = from_fn(|n| load[n] * s[n]) } }
    drop((shed, load, strange, whole, calved));
    // Brooks run muddy in floods alone, which come all the time where it rains nearly every day, but the melt of glaciers all summer. Tannin sticks to clay.
    par::chunks(&mut out, MAP, |r, row| for (c, o) in row.iter_mut().enumerate() {
        let p = r * MAP + c;
        let (silt, great) = (o[0].min(o[1] * (1.0 - FLOUR) / FLOUR), if pond(p) { most[body[p] as usize] } else { flow[p] });
        let floods = 3000.0 / (1.0 + 30.0 * ((air.rain(p).min(2.0 * air.wet(7, p)) - 1.3) / 0.8).clamp(0.0, 1.0));
        o[0] = silt + (o[0] - silt) * (great + 1.0) / (great + floods);
        o[2] /= 1.0 + o[0] / 80.0;
    });
    let fed = parted(flow, |p| if still[p] { 0.0 } else { ponds[p][1] as f32 / SAMPLES * PIXEL as f32 }, &mut out);

    // What comes to still waters, from rivers and from ice, drifts on from all of them there. The most of it lies in deltas.
    let source = |p: usize, mud: f32, [a, b, c]: Load| {
        let lost = if sea[p] { [1.0; 2] } else { let k = kept[body[p] as usize]; [k[0].max(0.04), k[1].max(0.3)] };
        Source { at: p as u32, mud: mud.max(0.01), load: [a * lost[0], b * lost[1], c] }
    };
    let (mut mouths, mut fronts) = (Vec::new(), Vec::new());
    for (k, (&p, &t)) in order.iter().zip(&to).enumerate() {
        let (p, next) = (p as usize, order[t as usize] as usize);
        if still[p] || !still[next] && t as usize != k { continue }
        let q = if still[next] { next } else { p };
        for q in std::iter::once(q).chain(beside(q)).filter(|&q| still[q]) { mouths.push(source(q, out[p][0] * fed[p] / 1e3, out[p])) }
    }
    for p in (0..AREA).filter(|&p| still[p] && thaw[p] > 0.0) {
        fronts.push(source(p, MELT * POURS / 1e3 * thaw[p], [MELT * (1.0 - FLOUR) * thaw[p], MELT * FLOUR * thaw[p], 0.0]))
    }
    let far = grid::blurred(&inside(&still, 60), MAP, 1.0, [Past::Mirror; 2]);
    let far = map(|p| if sea[p] { far[p] } else { 0.0 });
    // The wind stirs up the floor of shallow lakes, the more the more clay lies there: little where sheets of ice have scoured the land.
    par::chunks(&mut out, MAP, |r, row| for (c, o) in row.iter_mut().enumerate() {
        let p = r * MAP + c;
        if salt[p] { *o = [0.0; 3] } else if pond(p) {
            let (biome, rock) = (air.byte(2, p) & 15, air.byte(2, p) >> 4);
            let clay = (COVER[biome as usize] * LOOSE[rock as usize]).powf(0.25) * if biome > biome::ICE && biome <= biome::MIXED { 0.2 } else { 1.0 };
            o[0] += STIRRED * clay * (-(depth[p] / WAVES).powi(2)).exp();
        } else if still[p] { *o = [o[0] * 0.2, o[1] * 0.5, o[2] * 0.3] }
    });
    // The coast lies to its right in the north and to its left in the south, and the trades carry it west by the equator.
    let turn = |p: usize| {
        let ([latitude, west, up], at) = (lay.at(p), |r: usize, c: usize| far[r.min(MAP - 1) * MAP + c.min(MAP - 1)]);
        let (r, c, turn) = (p / MAP, p % MAP, (latitude / 10.0).clamp(-1.0, 1.0));
        let across = (at(r + 1, c) - at(r.saturating_sub(1), c)) * west - (at(r, c + 1) - at(r, c.saturating_sub(1))) * up;
        if turn + (1.0 - turn.abs()) * if across == 0.0 { 0.0 } else { across.signum() } > 0.0 { 1.0 } else { -1.0 }
    };
    drifted(&mouths, false, |p| still[p], &salt, &deep, &far, turn, &mut out);
    // Melt finds its way through straits as well.
    drifted(&fronts, true, |p| still[p] || lake(p) > 0.1, &salt, &deep, &far, turn, &mut out);
    // Where the waters of two mouths meet at sea they mingle.
    let open = grid::blurred(&map(|p| sea[p] as u8 as f32), MAP, 0.8, [Past::Mirror; 2]);
    for n in 0..3 {
        let a = grid::blurred(&map(|p| if sea[p] { (1.0 + out[p][n]).log2() } else { 0.0 }), MAP, 0.8, [Past::Mirror; 2]);
        par::chunks(&mut out, MAP, |r, row| for (c, o) in row.iter_mut().enumerate() {
            let p = r * MAP + c;
            if sea[p] { o[n] = (a[p] / open[p].max(1e-6)).exp2() - 1.0 }
        });
    }
    // A place takes after the greatest water beside it, unless its own is a tenth as great, and one with small lakes after great rivers alone.
    let great = |p: usize| if still[p] { 500.0 } else { fed[p] } + 1e-3;
    blocks(&map(|p| {
        let (mut most, mut from) = ((10.0 * great(p)).max(if lake(p) > 0.02 { 1000.0 } else { 0.0 }), p);
        for k in 0..9 {
            let q = (p + (2 - k / 3) * MAP + 2 - k % 3).wrapping_sub(MAP + 1) & (AREA - 1);
            if great(q) > most { (most, from) = (great(q), q) }
        }
        let [mud, flour, tannin] = out[from];
        let stain = ((1.0 + tannin).log2() / STAINS - (1.0 + flour).log2() / FLOURS).clamp(-1.0, 1.0);
        [(255.0 * ((1.0 + mud).log2() / MUDS).clamp(0.0, 1.0)).round_ties_even() as u8, (127.0 + 127.0 * stain).round_ties_even() as u8]
    }))
}

/// Cubic metres a second that the land of a pixel yields, and what runs off it carries.
fn shed(air: Air, p: usize, slope: f32, height: f32, [peak, range]: [f32; 2], ice: f32) -> [f32; 4] {
    let (rain, bare, biome, rock) = (air.rain(p), air.byte(3, p) as f32 / 255.0, (air.byte(2, p) & 15) as usize, (air.byte(2, p) >> 4) as usize);
    let year = 0.5 * (air.warmth(4, p) + air.warmth(5, p)) - crate::catalog::layout::LAPSE * height.max(0.0);
    let most = (0.46 * (0.0432 * year).exp()).min(1.35);  // As `weather` in rivers.
    let runoff = (rain - 0.99 * rain / (1.0 + (rain / most).powf(3.28)).powf(1.0 / 3.28)).max(1e-4);
    let mud = MUD * COVER[biome] * LOOSE[rock] * (1.0 - bare) * (slope / 0.05).powf(STEEP) * (rain / runoff).powf(PARCHED)
        * (peak.max(50.0) / 1500.0).powf(HIGH) / (1.0 + (-year / 3.0).exp()).powf(WARM)
        + if rock < SOFT { SHED * ((range - 2000.0) / 1500.0).clamp(0.0, 1.0) * ((700.0 - height) / 300.0).clamp(0.0, 1.0) } else { 0.0 };
    let silt = 5000.0 * ice / runoff.sqrt();  // A glacier grinds two millimetres of rock in a year, and more where much snow falls.
    // Peat grows where no season is dry.
    let (level, wet) = ((-slope / 0.006).exp(), ((rain.min(2.0 * air.wet(7, p)) / most - 0.77) / 0.47).clamp(0.0, 1.0));
    let tannin = (LITTER[biome] + PEAT[biome] * SOUR[rock] * level * wet) * (1.0 - ice);
    [runoff * SQUARE / YEAR, mud * (1.0 - ice) + 0.6 + silt * (1.0 - FLOUR), silt * FLOUR, tannin]
}

/// The pixels with a river, from the ends of the rivers up, and for each of them the place in that order of the one that its river runs on into, or its own where
/// it ends. `left` tells the metres that it has yet to fall.
fn downstream(flow: &[f32], left: &[f32], sea: &[bool], lake: impl Fn(usize) -> f32) -> (Vec<u32>, Vec<u32>) {
    const LEVEL: f32 = 0.1;
    const NEW: u32 = u32::MAX;
    let mut some: Vec<u64> = (0..AREA).filter(|&p| flow[p] > 0.0).map(|p| (rank(left[p]) as u64) << 32 | p as u64).collect();
    some.sort_unstable();
    // The lowest first, and of them the greatest river.
    let entry = |high: f32, p: usize, way: usize| Reverse((rank(high) as u128) << 96 | (rank(-flow[p]) as u128) << 64 | (p as u128) << 32 | way as u128);
    // They end by the sea and at its level, where they dry up, and in a lake that none leaves. Which stretch of level river each pixel lies on, from 1 on.
    let (mut heap, mut stretch, mut all, mut count) = (BinaryHeap::new(), vec![0u32; AREA], Vec::new(), 0);
    for p in some.iter().map(|&k| k as u32 as usize) {
        if stretch[p] > 0 { continue }
        let (mut ends, mut come, mut i) = (lake(p) > 0.3 || left[p] < 0.5 || (left[p] - 1e6).abs() < 0.5, (0.0, p), 0);
        count += 1;
        stretch[p] = count;
        all.clear();
        all.push(p);
        while i < all.len() {
            let (k, near) = (all[i], beside(all[i]));
            i += 1;
            if near.iter().any(|&n| sea[n]) && !near.iter().any(|&n| flow[n] > 0.8 * flow[k] && (left[n] < left[k] || flow[n] > flow[k])) {
                heap.push(entry(left[k], k, k));
                ends = false
            }
            for n in near.into_iter().filter(|&n| flow[n] > 0.0) {
                ends &= left[n] > left[p] - LEVEL || left[p] < 0.5;
                if stretch[n] == 0 && (left[n] - left[p]).abs() < LEVEL { stretch[n] = count; all.push(n) }
                if left[n] >= left[p] + LEVEL && flow[n] > come.0 { come = (flow[n], k) }
            }
        }
        if !ends { continue }
        // The end of a level stretch lies farthest along from where its greatest river comes in.
        let (from, mut i) = (stretch[come.1], 0);
        all.clear();
        all.push(come.1);
        stretch[come.1] = u32::MAX;
        while i < all.len() { for n in beside(all[i]) { if stretch[n] == from && flow[n] > 0.5 * come.0 { stretch[n] = u32::MAX; all.push(n) } } i += 1 }
        let last = all[all.len() - 1];
        heap.push(entry(left[last], last, last));
    }
    drop(stretch);
    let (mut turn, mut order, mut to) = (vec![NEW; AREA], Vec::with_capacity(some.len()), Vec::with_capacity(some.len()));
    for p in some.first().into_iter().chain(&some).map(|&k| k as u32 as usize) {
        if heap.is_empty() && turn[p] == NEW { heap.push(entry(left[p], p, p)) }
        while let Some(Reverse(e)) = heap.pop() {
            let (high, k) = (unrank((e >> 96) as u32), (e >> 32) as u32 as usize);
            if turn[k] != NEW { continue }
            turn[k] = order.len() as u32;
            order.push(k as u32);
            to.push(e as u32);
            // Upstream alone, over no divide, and from no brook that ends beside a great river into that.
            for n in beside(k) {
                let up = left[n] - left[k];
                if flow[n] > 0.0 && flow[n] < 3.0 * flow[k] && turn[n] == NEW && up > -5.0 && up < 9e5 { heap.push(entry(high.max(left[n]), n, k)) }
            }
        }
    }
    // Of all lower pixels beside it the next is the highest, on the same river before any greater one.
    for (i, (&k, to)) in order.iter().zip(&mut to).enumerate() {
        let (k, mut best) = (k as usize, f64::MIN);
        for n in beside(k) {
            if *to == k as u32 || turn[n] >= i as u32 || flow[n] <= 0.8 * flow[k] || left[n] >= left[k] + LEVEL { continue }
            let own = left[n] as f64 + turn[n] as f64 * 1e-8 + if flow[n] < 1.5 * flow[k] { 1e7 } else { 0.0 };
            if own > best { (best, *to) = (own, n as u32) }
        }
    }
    for t in &mut to { *t = turn[*t as usize] }
    (order, to)
}

/// What the river of each pixel of the order carries: what comes with the runoff there and from above, and with the melt where ice feeds it more than that. So much
/// of it stays afloat, and in a lake, whose water is all of one kind, what is `kept` there. And whether the river comes out of nowhere, as it does where it runs on
/// from an arm of the sea, and what each lake carries, into which `calved` ice melts.
fn handed(
    order: &[u32], to: &[u32], flow: &[f32], shed: &[[f32; 4]], thaw: &[f32], slope: &[f32], body: &[u32], kept: &[Load], calved: &[f64],
) -> (Vec<Load>, Vec<bool>, Vec<Load>) {
    let melt = [MELT * (1.0 - FLOUR), MELT * FLOUR, 0.0];
    let (mut held, mut came): (Vec<_>, Vec<_>) = calved.iter().map(|&c| (melt.map(|m| m as f64 * c), c + 1e-9)).unzip();
    let (mut total, mut water): (Vec<Load>, Vec<f32>) = order.iter().map(|&p| { let [runoff, own @ ..] = shed[p as usize]; (own.map(|v| v * runoff), runoff) }).unzip();
    let (mut out, mut most, mut strange) = (vec![[0f32; 3]; order.len()], vec![0f32; order.len()], vec![true; order.len()]);
    for k in (0..order.len()).rev() {
        let (p, t) = (order[k] as usize, to[k] as usize);
        let (f, l, beyond) = (flow[p], body[p] as usize, body[order[t] as usize] as usize);
        if thaw[p] > 0.0 && f > water[k] { for (o, m) in total[k].iter_mut().zip(melt) { *o += (f - water[k]) * m * thaw[p] } water[k] = f }
        strange[k] = water[k] < 0.3 * f && (most[k] < 0.5 * f || strange[k]);
        out[k] = from_fn(|n| total[k][n] / water[k] * if slope[p] < 0.003 { (-PLAIN[n]).exp() } else { 1.0 });
        if l > 0 {
            let [runoff, own @ ..] = shed[p];
            for (h, v) in held[l].iter_mut().zip(own) { *h += (v * runoff) as f64 }
            came[l] += runoff as f64;
            if t == k || beyond != l { out[k] = from_fn(|n| (held[l][n] / came[l]) as f32 * kept[l][n]) }
        }
        if beyond > 0 && beyond != l { for (h, v) in held[beyond].iter_mut().zip(out[k]) { *h += (v * f) as f64 } came[beyond] += f as f64 }
        if t != k {
            let more = water[k].min(f);
            for n in 0..3 { total[t][n] += out[k][n] * more }
            water[t] += more;
            if f > most[t] { (most[t], strange[t]) = (f, strange[k]) }
        }
    }
    // A river that cuts the corner of a pixel has passed it by, or ends some pixels early by the sea. They take after the one beside them.
    let mut place = vec![u32::MAX; AREA];
    for (k, &p) in order.iter().enumerate() { place[p as usize] = k as u32 }
    for _ in 0..4 { for k in 0..order.len() {
        let p = order[k] as usize;
        if water[k] >= 0.3 * flow[p] || body[p] > 0 { continue }
        let mut main = k;
        for m in beside(p).map(|q| place[q] as usize) { if m != u32::MAX as usize && water[m] > (0.3 * flow[order[m] as usize]).max(water[main]) { main = m } }
        if main != k { (out[k], strange[k], water[k]) = (out[main], strange[main], flow[p]) }
    } }
    let mixed = held.iter().zip(&came).zip(kept).map(|((h, c), k)| from_fn(|n| (h[n] / c) as f32 * k[n])).collect();
    (out, strange, mixed)
}

/// Gives the wide arms of great rivers that their lines do not follow what these carry, each what the nearest does, and tells the flow that feeds each pixel. An
/// arm is `broad`er than its own brooks could make it.
fn parted(flow: &[f32], broad: impl Fn(usize) -> f32, out: &mut [Load]) -> Vec<f32> {
    let (mut fed, mut seen) = (flow.to_vec(), vec![false; AREA]);
    // Step by step from all of them at once, the greatest first.
    let mut todo: Vec<[usize; 2]> = (0..AREA).filter(|&k| flow[k] > 1000.0 && broad(k) > 160.0).map(|k| [k; 2]).collect();
    todo.sort_unstable_by_key(|&[k, _]| Reverse(rank(flow[k])));
    for _ in 0..60 {
        let mut next = Vec::new();
        for [k, main] in todo { for n in beside(k) {
            if seen[n] || broad(n) <= f32::max(160.0, 24.0 * flow[n].sqrt()) || flow[n] >= 0.01 * flow[main] { continue }
            (seen[n], fed[n], out[n]) = (true, flow[main], out[main]);
            next.push([n, main]);
        } }
        todo = next;
    }
    fed
}

/// Pixels from each that is marked to the nearest that is not, up to `reach`.
fn inside(mark: &[bool], reach: usize) -> Vec<f32> {
    // Along the columns first.
    let mut up: Vec<u8> = mark.iter().map(|&m| if m { reach as u8 + 1 } else { 0 }).collect();
    for r in 1..MAP { let (before, here) = up.split_at_mut(r * MAP); for (h, b) in here[..MAP].iter_mut().zip(&before[(r - 1) * MAP..]) { *h = (*h).min(b + 1) } }
    for r in (0..MAP - 1).rev() {
        let (here, after) = up.split_at_mut((r + 1) * MAP);
        for (h, b) in here[r * MAP..].iter_mut().zip(&after[..MAP]) { *h = (*h).min(b + 1) }
    }
    map(|p| {
        let (row, c) = (&up[p / MAP * MAP..][..MAP], p % MAP);
        let mut best = (row[c] as usize).pow(2);
        for d in 1..=reach {
            if d * d >= best { break }
            for a in [c.checked_sub(d), Some(c + d).filter(|&a| a < MAP)].into_iter().flatten() { best = best.min((row[a] as usize).pow(2) + d * d) }
        }
        (best as f32).sqrt().min(reach as f32)
    })
}

/// A pixel of water to which something comes: mud in kilograms a second, and what a litre holds there.
struct Source { at: u32, mud: f32, load: Load }

/// Carries what comes to the sources on through others that are `open`. The more mud it is the farther it drifts, along a coast four times as far the way that
/// `turn` tells as against it, and little `far` off it or over `deep` floor. In lakes, which have no coast to tell, it spreads evenly, and the flour of melt the
/// farthest, for that rises to the top.
fn drifted(sources: &[Source], melt: bool, open: impl Fn(usize) -> bool, salt: &[bool], deep: &[f32], far: &[f32], turn: impl Fn(usize) -> f32, out: &mut [Load]) {
    const WIDE: f32 = PIXEL as f32;
    // Metres over which it fades by e times along a coast, off it, and in a lake.
    let spread: Vec<[f32; 3]> = sources.iter().map(|s| {
        let (along, across) = (690e3 * (s.mud / 4e4).powf(0.6), 26e3 * (s.mud / 4e4).powf(0.4));
        [along, across, 0.5 * (along * across).sqrt()]
    }).collect();
    let start = |s: &Source| (s.load[0] + 0.1).ln();
    let (mut best, mut seen, mut heap) = (vec![f32::INFINITY; AREA], vec![false; AREA], BinaryHeap::new());
    for (n, (s, [along, _, even])) in sources.iter().zip(&spread).enumerate() {
        // The water of a brook is lost at once.
        let key = 0.5 * WIDE / if salt[s.at as usize] { along } else { even } - start(s);
        if key < best[s.at as usize] { best[s.at as usize] = key; heap.push(Reverse((rank(key), s.at, n as u32))) }
    }
    while let Some(Reverse((key, p, n))) = heap.pop() {
        let (key, p, s, [along, across, even]) = (unrank(key), p as usize, &sources[n as usize], spread[n as usize]);
        if seen[p] { continue }
        seen[p] = true;
        // Clay clots in salt water, but swell and tides stir it up again where that is shallow.
        let (wide, fade) = (far[p] > 0.0, key + start(s) + (far[p] - 1.5).max(0.0) * WIDE / across * (1.0 + deep[p] / 60.0));
        let fades = [fade, if melt && !wide { 0.15 * fade } else { fade }, 0.8 * fade];
        let mut share = fades.map(|f| (-f).exp());
        if wide { share[0] = share[0].max(0.7 * (-deep[p] / 6.0 - fade / 4.0).exp()) }
        for k in 0..3 { out[p][k] += (s.load[k] - out[p][k]) * share[k] }
        if fades[1].min(fades[2]) > 13.0 { continue }
        let (r, c, at) = (p / MAP, p % MAP, |r: usize, c: usize| far[r.min(MAP - 1) * MAP + c.min(MAP - 1)]);
        let [north, east] = [at(r + 1, c) - at(r.saturating_sub(1), c), at(r, c + 1) - at(r, c.saturating_sub(1))];
        let turned = if wide { turn(p) / north.hypot(east).max(1e-6) } else { 0.0 };
        for q in grid::around(p, MAP, MAP).filter(|&q| !seen[q] && open(q)) {
            let [j, i] = [(q / MAP) as f32 - r as f32, (q % MAP) as f32 - c as f32];
            let way = if j * i == 0.0 { 1.0 } else { std::f32::consts::SQRT_2 };
            let next = key + WIDE * if wide { (way + 3.0 * ((j * east - i * north) * turned).max(0.0)) / along } else { way / even };
            if next < best[q] { best[q] = next; heap.push(Reverse((rank(next), q as u32, n))) }
        }
    }
}

/// The blocks that hold both channels: of each of them the most and the least of 4 x 4 pixels, and three bits for each pixel that tell how far it lies between.
fn blocks(codes: &[[u8; 2]]) -> Vec<u8> {
    const W: usize = MAP / 4;
    let mut out = vec![0; AREA];
    par::chunks(&mut out, 16 * W, |r, row| for (c, block) in row.as_chunks_mut::<16>().0.iter_mut().enumerate() { for (n, half) in block.as_chunks_mut::<8>().0.iter_mut().enumerate() {
        let all: [u8; 16] = from_fn(|k| codes[(4 * r + k / 4) * MAP + 4 * c + k % 4][n]);
        let (most, least) = all.iter().fold((0, 255), |(a, b), &v| (v.max(a), v.min(b)));
        let step = |v: u8| ((most - v) as f32 * 7.0 / (most - least).max(1) as f32).round_ties_even() as u64;
        let bits = all.iter().enumerate().fold(0, |bits, (k, &v)| bits | match step(v) { 0 => 0, 7 => 1, s => s + 1 } << (3 * k));
        *half = (most as u64 | (least as u64) << 8 | bits << 16).to_le_bytes();
    } });
    out
}
