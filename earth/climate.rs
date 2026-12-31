//! How high trees and snow lie, rain, biomes with the rocks under them, sand, and the air of summer and of winter, 8 km to a pixel: twelve maps of bytes one after
//! another, rows from the south. `worldgen/climate.rs` and `catalog/biome.rs` tell what the bytes mean.
//!
//! The air is as measured, and the plants are those that would grow if there were no people. The books tell of the pixels with land or shelf alone, `pixels`. The sea is told by cells of 64 km.
use super::{edits::{self, Edit}, grid::{self, Past, ball}, ground::Earth, store};
use crate::catalog::layout::{COLDEST, HIGHEST, LAPSE, LOWEST, MAP, PIXEL, ROOT, WARMEST, WETTEST};
use crate::catalog::{biome::*, par, rock, simd::W};
use crate::worldgen::{climate, map::{AREA, pixel}};
use std::array::from_fn;

/// Wet land without trees that hardly freezes bears the grass of the Faroes, which the engine has where no biome is.
const HEATH: u8 = 12;
/// Pixels that the look of the land reaches out over the sea.
const REACH: f32 = 25.0;
const KM: f32 = PIXEL as f32 / 1000.0;
/// What a book says of a pixel: it holds land, ice that is wider than a few pixels, one of the Dry Valleys, or the middle of a glacier.
const DRY: u8 = 1;
const ICY: u8 = 2;
const VALLEY: u8 = 4;
const GLACIER: u8 = 8;
/// `climate-firn` tells for each pixel of the map the metres above which glaciers gain more snow than melts, in halves, and this far from any.
const AFAR: i16 = 18_000;

/// How much of a dune field lies bare under so many metres of rain a year.
const BARE: [[f32; 2]; 10] =
    [[0.05, 0.98], [0.075, 0.95], [0.125, 0.83], [0.175, 0.58], [0.225, 0.33], [0.275, 0.19], [0.35, 0.16], [0.5, 0.08], [0.8, 0.03], [1.2, 0.0]];
/// What is known of a pixel with land or shelf, or of the middle of a cell of the sea.
#[derive(Clone, Copy, Default)]
struct Spot {
    /// The number of its pixel.
    p: usize,
    /// °C of the warmest and the coldest quarter, metres of rain in a year and in these quarters.
    warm: f32, cold: f32, rain: f32, summer: f32, winter: f32,
    /// Metres above the sea of the ground on average, of the lowest and of the hilltops, and from where on trees and summer's thaw end.
    height: f32, low: f32, high: f32, woods: f32, snow: f32,
    /// Share of dunes, awake or asleep.
    dunes: f32,
    lat: f32, lon: f32,
}
impl Spot {
    /// The unit vector from the Earth's centre.
    fn at(&self) -> [f32; 3] { ball(self.lat as f64, self.lon as f64) }
}
/// How much speaks for each biome.
type Share = [f32; COUNT];

fn book<T: store::Plain>(e: &Earth, name: &str) -> Vec<T> { store::read(&e.root, name).unwrap() }

/// The pixels with land or shelf, in the order in which books tell of them.
pub fn pixels(e: &Earth) -> Vec<u32> { book(e, "climate-pixels") }

/// Maps of bytes of which a book tells for these pixels. All others take after the nearest.
pub fn laid(e: &Earth, name: &str) -> Vec<u8> {
    let (land, told, mut own) = (pixels(e), book::<u8>(e, name), vec![u32::MAX; AREA]);
    for (k, &p) in land.iter().enumerate() { own[p as usize] = k as u32 }
    let near = grid::closest(|p| own[p] != u32::MAX, MAP, MAP);
    many(told.len() / land.len() * AREA, |n| told[n / AREA * land.len() + own[near[n % AREA] as usize] as usize])
}

/// The ID that a line of the edits names.
pub fn named(ids: &[&str], word: &str) -> u8 {
    ids.iter().position(|i| i.eq_ignore_ascii_case(word)).unwrap_or_else(|| panic!("edits.txt: what is {word}?")) as u8
}

/// Does something to each of many, on all threads.
fn every<T: Send>(all: &mut [T], work: impl Fn(usize, &mut T) + Sync) {
    par::chunks(all, MAP, |row, all| for (i, v) in all.iter_mut().enumerate() { work(row * MAP + i, v) })
}
/// `par::map` for many small things.
pub fn many<T: Copy + Default + Send>(count: usize, make: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let mut out = vec![T::default(); count];
    every(&mut out, |n, v| *v = make(n));
    out
}

/// A number held between 0 and 1.
fn part(x: f32) -> f32 { x.clamp(0.0, 1.0) }
/// Square kilometres of the chord between two places.
fn chord(a: [f32; 3], b: [f32; 3]) -> f32 { (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>() * (6371.0 * 6371.0) }

/// Cells of so many pixels to a side, on which maps that run smoothly are told, and the number of the pixel in the middle of one.
const CELL: usize = 8;
const CELLS: usize = MAP / CELL;
fn middle(c: usize) -> usize { (c / CELLS * CELL + CELL / 2) * MAP + c % CELLS * CELL + CELL / 2 }
fn cell(p: usize) -> usize { p / MAP / CELL * CELLS + p % MAP / CELL }
/// A map on cells blurred over so many pixels.
fn soft(cells: &[f32], wide: f64) -> Vec<f32> { grid::blurred(cells, CELLS, (wide * wide - 16.0).sqrt() / CELL as f64, [Past::Mirror; 2]) }
/// What a map on cells holds at a pixel.
fn at(cells: &[f32], p: usize) -> f32 { let [x, y] = [p % MAP, p / MAP].map(|k| (k as f64 + 0.5) / CELL as f64 - 0.5); grid::between(cells, CELLS, x, y) }
/// Kilometres to the nearest pixel of some.
fn away(p: usize, near: &[u32]) -> f32 { if near[p] == u32::MAX { f32::MAX } else { grid::apart(p, near[p], MAP) * KM } }

/// What the sources know: of the pixels of the books, and then of the cells.
fn measured(e: &Earth, land: &[u32]) -> Vec<Spot> {
    let ([sea, air], ground, dunes) = (["climate-sea", "climate-air"].map(|n| book::<u16>(e, n)), book::<i16>(e, "climate-ground"), book::<u8>(e, "climate-dunes"));
    let place = |p: usize| [p % MAP, p / MAP].map(|k| (k as f64 + 0.5) * PIXEL - ROOT / 2.0);
    // Beyond the sheet goes on what lies at its edge.
    let whole = grid::closest(|c| { let [x, y] = place(middle(c)); e.sheet.holds(x, y) }, CELLS, CELLS);
    many(land.len() + CELLS * CELLS, |k| {
        let sunk = k.checked_sub(land.len());
        let p = sunk.map_or_else(|| land[k] as usize, middle);
        let [x, y] = place(sunk.map_or(p, |c| middle(whole[c] as usize)));
        let globe = e.sheet.at(x, y);
        let own = |m: usize| sunk.map_or_else(|| air[m * land.len() + k], |c| sea[m * CELLS * CELLS + c]) as f32;
        let [height, low, high] = if sunk.is_some() { [0.0, -1000.0, -1000.0] } else { from_fn(|m| ground[m * land.len() + k] as f32) };
        Spot {
            // Hundredths of a kelvin and quarters of a millimetre.
            warm: own(0) / 100.0 - 273.15, cold: own(1) / 100.0 - 273.15, rain: own(2) / 4000.0, summer: own(3) / 4000.0, winter: own(4) / 4000.0,
            p, height, low, high, woods: 0.0, snow: 0.0, dunes: if sunk.is_some() { 0.0 } else { dunes[k] as f32 / 255.0 },
            lat: globe.latitude() as f32, lon: globe.longitude() as f32,
        }
    })
}

/// How far summer and winter differ: 1 from 25 °C between the warmest and the coldest month on.
fn seasons(s: &Spot) -> f32 { ((s.warm - s.cold) * 1.1 / 25.0).min(1.0) }
/// Metres of rain that plants could use in a year, from the °C of its warmest and its coldest quarter.
pub fn need(warm: f32, cold: f32) -> f32 { (climate::mild(W::all(warm), W::all(cold)).first() + 4.0).max(3.0) / 18.4 }

/// Metres above the sea where cold ends the woods, and from which on snow lies through the summer.
fn edges(f: &[Spot], land: usize) -> Vec<[f32; 2]> {
    let mut hills = vec![0.0; AREA];
    for s in &f[..land] { hills[s.p] = s.height }
    let hills = grid::blurred(&hills, MAP, 8.0, [Past::Mirror; 2]);
    many(f.len(), |k| {
        let s = &f[k];
        let warm = s.warm + LAPSE * s.height;
        // Snow outlasts the warmer summers the more of it falls and the lower the sun stands, unless winters are mild: these numbers keep white what feeds the
        // glaciers, from Ellesmere Island to Patagonia.
        let snow = (6.0 * s.rain.max(0.05).ln() - 6.4 + 0.132 * s.lat.abs()).min(6.5 * seasons(s) - 0.5);
        // High deserts have none: the volcanoes of the Atacama stand bare up to some 6,000 m.
        let dry = part((25.0 - 1000.0 * s.rain / ((s.warm + s.cold) / 2.0 + 10.0).max(0.1)) / 15.0) * part(s.height / 1000.0 - 2.5);
        let trees = (warm - 6.4 - 3.8 * seasons(s)) / LAPSE;
        // Lone small mountains stand in the wind and warm themselves little.
        let lone = part((260.0 - hills[s.p]) / 200.0);
        [trees - 0.3 * lone * trees.max(0.0), (warm - snow + dry * (snow + 4.0).max(0.0)) / LAPSE]
    })
}

/// The height from which on snow lies through the summer: no lower than the line of the glaciers about, and where there are any no higher than that, or than 350 m,
/// or the sea where its shores hardly thaw. `warm` is the °C of the warmest quarter there.
fn held(snow: f32, line: f32, sure: f32, there: bool, warm: f32) -> f32 { (snow + sure * (line - snow).max(0.0)).min(if there { line.max(350.0 * part(warm / 3.0)) } else { f32::MAX }) }

/// A pixel on the ground that decides what grows in it: high in the mountains the valleys, which keep woods where the slopes have none.
fn wooded(s: &Spot) -> Spot {
    let low = (s.woods - 300.0).max(s.low).min(s.height);
    let warmer = LAPSE * (s.height - low);
    Spot { warm: s.warm + warmer, cold: s.cold + warmer, height: low, ..*s }
}

/// What the map of plants shows: of how many of 16 points in the pixel it tells each biome, and by the number of ice cool mixed forest.
fn mapped(s: &Spot, plants: &[u8]) -> Share {
    let mut out: Share = from_fn(|k| (plants[k / 2] >> 4 * (k % 2) & 15) as f32);
    // Mixed forest with mild winters is one of broad leaves.
    let cool = std::mem::take(&mut out[ICE as usize]);
    out[if s.cold > -3.0 { BROADLEAF } else { MIXED } as usize] += cool;
    // A high plateau can outvote the forest in the bottom of a deep valley. Height already ends the woods up on the plateau.
    let floor = s.low.max(0.0);
    if s.high > s.woods && s.woods > floor + 300.0 && s.warm + LAPSE * (s.height - floor) > 11.5
        && [TAIGA, MIXED, BROADLEAF, LAUREL, JUNGLE].iter().any(|&id| out[id as usize] > 0.0) {
        out[TUNDRA as usize] = 0.0;
    }
    // The forests of the Paraná, where no season is dry, pass for savanna.
    if s.lat < -18.0 && s.lon < -38.0 && s.cold > 14.5 && s.winter > 0.1 && s.rain > 1.05 * need(s.warm, s.cold) {
        out[JUNGLE as usize] += std::mem::take(&mut out[SAVANNA as usize]);
    }
    let all = out.iter().sum::<f32>().max(1.0);
    out.map(|v| v / all)
}

/// The climate in terms whose differences weigh the same to plants, and the half of the globe, for each has its own.
type Terms = [f32; 6];
fn terms(s: &Spot) -> Terms {
    let log = |r: f32| (r + 1e-3).ln();
    [s.warm / 4.0, s.cold / 6.0, 1.5 * log(s.rain), 0.7 * log(s.summer), 0.5 * log(s.winter), (s.lat / 60.0).clamp(-0.5, 0.5)]
}
fn unlike(a: &Terms, b: &Terms) -> f32 { (0..6).map(|k| (a[k] - b[k]).powi(2)).sum() }

/// Climates and what grows there, in a tree of halves: at each knot the term that parts them and where, the knots of each level after those of the last,
/// then the leaves with 24 climates each.
struct Model { knots: Vec<(usize, f32)>, leaves: Vec<([[W; 6]; 3], [u8; 24])> }
const LEVELS: usize = 13;
/// How many climates speak for each.
const VOICES: usize = 30;
/// The likest climates found so far, how unlike each is and what grows there, and the most unlike of them.
struct Found { far: [f32; VOICES], kind: [u8; VOICES], last: usize }

impl Model {
    const SIZE: usize = 24 << LEVELS;
    fn new(all: &[(Terms, u8)]) -> Model {
        assert_eq!(all.len(), Model::SIZE);
        let (mut order, mut knots): (Vec<u32>, _) = ((0..all.len() as u32).collect(), Vec::new());
        for level in 0..LEVELS {
            let many = all.len() >> level;
            let widest = par::map(1 << level, |c| {
                let own = |k: usize| order[c * many..][..many].iter().map(move |&n| all[n as usize].0[k]);
                let wide = |k: usize| own(k).fold(f32::MIN, f32::max) - own(k).fold(f32::MAX, f32::min);
                (0..6).max_by(|&a, &b| wide(a).total_cmp(&wide(b))).unwrap()
            });
            let term = |n: u32, c: usize| all[n as usize].0[widest[c]];
            par::chunks(&mut order, many, |c, o| { o.select_nth_unstable_by(many / 2, |&a, &b| term(a, c).total_cmp(&term(b, c))); });
            knots.extend((0..1 << level).map(|c| (widest[c], term(order[c * many + many / 2], c))));
        }
        let leaf = |o: &[u32]| (from_fn(|v| from_fn(|k| W::each(|n| all[o[8 * v + n] as usize].0[k]))), from_fn(|n| all[o[n] as usize].1));
        Model { knots, leaves: order.chunks_exact(24).map(leaf).collect() }
    }
    /// What the likest climates bear. `last` holds the climate that was asked for before and how unlike the last of its voices was: with these the search begins.
    fn ask(&self, q: &Terms, last: &mut (Terms, f32)) -> Share {
        let most = if last.1 < f32::MAX { (last.1.sqrt() + unlike(q, &last.0).sqrt() + 1e-3).powi(2) } else { f32::MAX };
        let mut found = Found { far: [most; VOICES], kind: [SEA; VOICES], last: 0 };
        self.look(q, 0, 0.0, [0.0; 6], &mut found);
        *last = (*q, found.far[found.last]);
        let mut out = [0.0; COUNT];
        for k in found.kind { out[k as usize] += 1.0 / VOICES as f32 }
        out
    }
    /// `least` tells how unlike all beyond a knot are at least, and `off` what of that each term gives.
    fn look(&self, q: &Terms, knot: usize, least: f32, off: Terms, found: &mut Found) {
        if let Some(leaf) = knot.checked_sub(self.knots.len()) {
            let (blocks, kinds) = &self.leaves[leaf];
            for (v, block) in blocks.iter().enumerate() {
                let far = (0..6).fold(W::ZERO, |sum, k| { let d = block[k] - q[k]; sum + d * d });
                let mut near = far.lt(found.far[found.last]).bits();
                while near != 0 {
                    let n = near.trailing_zeros() as usize;
                    near &= near - 1;
                    if far.lane(n) >= found.far[found.last] { continue }
                    (found.far[found.last], found.kind[found.last]) = (far.lane(n), kinds[8 * v + n]);
                    found.last = (0..VOICES).fold(0, |a, b| if found.far[b] > found.far[a] { b } else { a });
                }
            }
            return;
        }
        let (k, cut) = self.knots[knot];
        let d = q[k] - cut;
        let (first, second) = if d < 0.0 { (2 * knot + 1, 2 * knot + 2) } else { (2 * knot + 2, 2 * knot + 1) };
        self.look(q, first, least, off, found);
        let farther = least + d * d - off[k] * off[k];
        if farther < found.far[found.last] { let mut off = off; off[k] = d; self.look(q, second, farther, off, found) }
    }
}

/// Open country that is known besides: its middle, kilometres to its borders and what grows there, the metres of rain a year from which
/// on woods stand there after all, and the only rock on which it lies, if one.
struct Open { at: [f32; 3], wide: f32, kind: u8, most: f32, rock: Option<u8> }
impl Open {
    fn of(line: &Edit) -> Open {
        let after = |word: &str| line.words.iter().position(|w| w == word).map(|k| &line.words[k + 1]);
        Open {
            at: ball(line.number(0), line.number(1)), wide: line.number(2) as f32, kind: named(&IDS, &line.words[3]),
            most: after("under").map_or(9.0, |w| w.parse().unwrap()),
            rock: after("on").map(|w| named(&rock::IDS, w)),
        }
    }
    /// How much speaks for it at a place: grass where it is not too wet, unless the list says how wet that is, and scrub where it is not too dry.
    fn bears(&self, s: &Spot, fray: f32, rock: u8) -> f32 {
        let kept = s.rain / need(s.warm, s.cold);
        if self.rock.is_some_and(|r| r != rock) { return 0.0 }
        let kind = part(if self.kind == MAQUIS { (kept - 0.25) / 0.1 } else if self.most < 9.0 { 1.0 } else { (2.4 - kept) / 0.8 });
        kind * part((self.most - s.rain) / 0.06) * (2.2 + 0.8 * fray - 2.2 * chord(s.at(), self.at) / self.wide.powi(2)).exp()
    }
}

/// The biome with the greatest share, or one that the climate bears. `fray` has the borders that the climate draws wander over a hundred kilometres and more.
fn suited(shares: &Share, s: &Spot, fray: f32) -> u8 {
    const COOL: &[u8] = &[TAIGA, MIXED, BROADLEAF];
    const HIGH: &[u8] = &[SEA, TAIGA, MIXED, BROADLEAF, LAUREL, MAQUIS, STEPPE, SAVANNA, JUNGLE];  // What gives way to tundra above the woods: all but desert.
    let first = (0..COUNT).fold(0, |a, b| if shares[b] > shares[a] { b } else { a }) as u8;
    // The west wind of the south, which no land breaks, dries what lies in the lee of its mountains.
    let thirst = 1.0 + 0.6 * part((-37.0 - s.lat) / 3.0) * part((57.0 + s.lat) / 2.0);
    let (warm, cold, [rain, summer, winter]) = (s.warm, s.cold, [s.rain, s.summer, s.winter].map(|r| r * (0.2 * fray).exp() / thirst));
    // Woods close above a half of what plants could use, and below a fifth lies desert, unless something surer than the climate tells of it.
    let (need, inner, north, unsure) = (need(warm, cold), s.lat.abs() < 50.0, s.lat > 20.0, shares.iter().all(|&v| v < 1.6));
    let (kept, broken) = (rain / need, part((s.high - s.low - 40.0) / 200.0));
    // Fire and drought keep woods off plains with cold winters and warm summers that are too dry for them.
    let burnt = warm > 17.5 && cold < 3.0 && rain + 4.0 * summer < (1.2 - 0.7 * broken) * need && unsure;
    let parched = summer < 1.3 * winter && 4.0 * summer < 0.45 * need && s.lat.abs() > 25.0;
    // Where the summer monsoon of Asia brings that much, sal and teak close their crowns through any dry winter.
    let closes = if s.lat > 5.0 && s.lon > 65.0 && s.lon < 150.0 { [0.8, 0.8] } else { [1.3, 1.8] };
    let rules: [(&[u8], bool, u8); 34] = [
        (COOL, kept < 0.25 || burnt, STEPPE),
        (&[MIXED, BROADLEAF], kept < 0.42 && warm > 17.0 && broken > 0.3, MAQUIS),
        // On broken ground fires stop, and pine, juniper and oak root in the rock.
        (&[STEPPE], north && unsure && warm > 17.0 && cold < 8.0 && broken > 0.25 && kept > 0.55 - 0.3 * broken && !burnt, MAQUIS),
        (&[MAQUIS], north && cold < 2.0 && kept > 0.5 && !burnt, MIXED),
        (&[TAIGA, MIXED, BROADLEAF, LAUREL, MAQUIS], s.dunes > 0.2 && kept < 0.6 && cold > -15.0, STEPPE),
        (&[TUNDRA], warm > 14.5, STEPPE),
        (&[TUNDRA], inner && rain < 0.15, DESERT),
        (&[TUNDRA], inner && rain < 0.35, STEPPE),
        (&[DESERT], kept > if cold < 0.0 { 0.13 } else { 0.25 }, STEPPE),
        (COOL, !north, LAUREL),
        (&[JUNGLE], warm < 19.0 || cold < 13.0, LAUREL),
        (&[LAUREL], s.lat > 13.0 && s.lon < -50.0 && cold < 14.0, MIXED),  // The pines and oaks of Mexico and of the south-east of North America.
        (&[LAUREL, JUNGLE], cold > 14.5 && winter < 0.06 && kept < closes[0], SAVANNA),
        (&[LAUREL, BROADLEAF, MIXED], parched && kept < 0.8 && cold > 0.0, MAQUIS),
        (&[LAUREL], kept < 0.62 && (warm < 16.0 || burnt), STEPPE),
        (&[LAUREL], kept < 0.62, MAQUIS),
        (&[LAUREL], north && summer < 0.25 && cold < 10.0, BROADLEAF),
        (&[BROADLEAF], warm < 18.5 && cold < -8.0 || warm < 16.8 && cold < -1.0, MIXED),
        (&[BROADLEAF], s.lon < -115.0 && rain > 0.9, MIXED),  // The great conifers of America's west coast.
        (&[SAVANNA], cold < 8.0 || parched, MAQUIS),
        (&[MAQUIS], !parched && unsure && kept > 0.8 && (cold > 2.0 || !north), LAUREL),
        (&[MAQUIS], !parched && unsure && kept > 0.8, MIXED),
        (&[LAUREL], cold > 15.5 && warm > 21.5, JUNGLE),
        (&[LAUREL], warm < 9.0 && s.lat.abs() < 25.0, STEPPE),
        (&[MAQUIS], cold < 2.0 && (kept < 0.5 - 0.25 * broken && unsure || burnt) || warm < 18.0 && kept < 0.5 && !north, STEPPE),
        (&[STEPPE, MAQUIS], cold > 11.5 && parched, MAQUIS),
        (&[STEPPE, MAQUIS], cold > 11.5 && !parched, SAVANNA),
        (&[SAVANNA], kept > closes[1], JUNGLE),
        (&[JUNGLE], kept < 0.8, SAVANNA),
        (&[SAVANNA], warm < 16.0, STEPPE),
        (&[STEPPE, SAVANNA, MAQUIS], kept < if cold < 0.0 { 0.12 } else { 0.16 }, DESERT),
        // The mountains of America's west bear conifers alone.
        (COOL, s.lon < -103.0 && s.lat > 31.0 && s.height > 900.0 && rain < if s.lon < -118.0 { 0.8 } else { 1.0 }, TAIGA),
        // Cold ends the woods, and so does the wind off a cool sea.
        (&[TAIGA, MIXED, BROADLEAF, LAUREL], warm < 10.5 && warm - cold < 7.0 && s.lat.abs() > 45.0, TUNDRA),
        (HIGH, s.height > s.woods + 150.0, TUNDRA),
    ];
    rules.iter().fold(first, |b, &(those, holds, other)| if holds && those.contains(&b) { other } else { b })
}

/// What the maps are made from besides the climate.
struct Known<'a> { e: &'a Earth, edits: &'a [Edit], land: Vec<u32>, marks: Vec<u8>, rocks: &'a [u8], hues: &'a [u8] }
impl Known<'_> {
    /// The pixels of which the book says something.
    fn marked(&self, mark: u8) -> Vec<bool> {
        let mut out = vec![false; AREA];
        for (&p, &m) in self.land.iter().zip(&self.marks) { out[p as usize] = m & mark != 0 }
        out
    }
    /// The number of the spot that tells of a pixel: its own, or that of its cell.
    fn find(&self, p: usize) -> usize { self.land.binary_search(&(p as u32)).unwrap_or(self.land.len() + cell(p)) }
    fn place(&self, lat: f64, lon: f64) -> usize { let [x, y] = self.e.sheet.place(lat, lon); pixel(x, y) }
    /// The spots up to `r` pixels about the place of a line of the edits, row by row.
    fn around(&self, l: &Edit, r: usize) -> impl Iterator<Item = usize> {
        let (p, n) = (self.place(l.number(0), l.number(1)) - r * MAP - r, 2 * r + 1);
        (0..n * n).map(move |k| self.find(p + k / n * MAP + k % n))
    }

    /// Give small islands the rain of their gauges, keeping the seasonality of the map.
    fn gauges(&self, spots: &mut [Spot]) {
        let mut rain = std::collections::BTreeMap::new();
        for l in edits::of(self.edits, "rain") {
            let (at, reach, annual) = (ball(l.number(0), l.number(1)), l.number(2) as f32, 0.001 * l.number(3) as f32);
            // Many points at sea name the same spot.
            let mut near: Vec<_> = self.around(l, (1.2 * reach / KM) as usize + CELL).collect();
            near.sort_unstable();
            near.dedup();
            for k in near {
                let d = chord(at, spots[k].at()) / (reach * reach);
                if d >= 1.0 { continue }
                let share = part(2.0 * (1.0 - d));
                let weight = share / d.max(0.001);
                let (sum, all, cover) = rain.entry(k).or_insert((0.0, 0.0, 0.0_f32));
                *sum += annual * weight;
                *all += weight;
                *cover = cover.max(share);
            }
        }
        for (k, (sum, all, cover)) in rain {
            let s = &mut spots[k];
            let annual = s.rain + cover * (sum / all - s.rain);
            let factor = annual / s.rain.max(0.001);
            s.rain = annual;
            s.summer *= factor;
            s.winter *= factor;
        }
    }

    /// The bytes of the maps, from what is known of the spots and what grows on the land.
    fn maps(&self, f: &[Spot], own: &[u8]) -> Vec<u8> {
        let count = self.land.len();
        let mut b = vec![SEA; AREA];
        for ((s, &m), &own) in f.iter().zip(&self.marks).zip(own) {
            b[s.p] = match own {
                _ if m & VALLEY != 0 => DESERT,
                _ if m & ICY != 0 || s.snow < 0.0 => ICE,  // Snow that lies through the year down to the sea packs into ice.
                TUNDRA if s.cold > -2.0 && s.rain > 0.5 && s.height < 1500.0 => HEATH,
                _ => own,
            }
        }
        let near = grid::closest(|p| b[p] != SEA, MAP, MAP);
        let mut bare = many(f.len(), |k| {
            let n = BARE.partition_point(|b| b[0] < f[k].rain).clamp(1, BARE.len() - 1);
            let [a, b] = [BARE[n - 1], BARE[n]];
            a[1] + (b[1] - a[1]) * part((f[k].rain - a[0]) / (b[0] - a[0]))
        });
        for l in edits::of(self.edits, "awake") {
            for k in self.around(l, 2) { bare[k] = if f[k].high - f[k].low < 300.0 { 2.0 } else { 0.0 } }
        }
        let high = |z: f32| (z - LOWEST) / (HIGHEST - LOWEST);
        let warm = |t: f32, s: &Spot| (t + LAPSE * s.height - COLDEST) / (WARMEST - COLDEST);
        let wet = |r: f32| (r / WETTEST).sqrt();
        let shares = |k: usize| {
            let s = &f[k];
            [high(s.woods), wet(s.rain), 0.0, s.dunes * bare[k], warm(s.warm, s), warm(s.cold, s), high(s.snow), wet(4.0 * s.winter)]
        };
        let byte = |v: f32| (255.0 * v).round() as u8;
        let sea: [Vec<f32>; 8] = from_fn(|m| (count..f.len()).map(|k| shares(k)[m]).collect());
        let mut out = many(12 * AREA, |n| match (n / AREA, n % AREA) {
            (2, p) => (if away(p, &near) <= REACH * KM { b[near[p] as usize] % HEATH } else { SEA }) | self.rocks[p] << 4,
            (8.., _) => self.hues[n - 8 * AREA],
            (m, p) => byte(at(&sea[m], p)),
        });
        for (s, own) in f.iter().zip(many(count, |k| shares(k).map(byte))) { for m in [0, 1, 3, 4, 5, 6, 7] { out[m * AREA + s.p] = own[m] } }
        out
    }
}

/// The maps, with what `rocks.rs` and `hues.rs` make.
pub fn bake(e: &Earth, edits: &[Edit], rocks: &[u8], hues: &[u8]) -> Vec<u8> {
    let known = Known { e, edits, land: pixels(e), marks: book(e, "climate-marks"), rocks, hues };
    let (land, marks, count) = (&known.land, &known.marks, known.land.len());
    let mut f = measured(e, land);
    known.gauges(&mut f);

    // Metres by which drought, wind, fire and the kinds of trees that a continent has keep woods lower than cold does.
    let edge = edges(&f, count);
    let trees: Vec<_> = edits::of(edits, "woods").map(|l| {
        let [lat, lon, high] = [0, 1, 2].map(|k| l.number(k));
        (ball(lat, lon), edge[known.find(known.place(lat, lon))][0] - high as f32)
    }).collect();
    let short = many(CELLS * CELLS, |c| {
        let near = |there| (-chord(f[count + c].at(), there) / (2.0 * 250.0 * 250.0)).exp();
        let (sum, all) = trees.iter().fold((0.0, 0.1), |(sum, all), &(there, short)| (sum + near(there) * short, all + near(there)));
        sum / all
    });
    // The line of the glaciers counts wholly up to 500 km from one, and not twice as far away. Where it is not told, that of the nearest place counts.
    let ([glacier, valley], firn) = ([GLACIER, VALLEY].map(|m| known.marked(m)), book::<i16>(e, "climate-firn"));
    let (ice, told) = par::join(|| grid::closest(|p| glacier[p], MAP, MAP), || grid::closest(|p| firn[p] < AFAR, MAP, MAP));
    let metres = |p: usize| 0.5 * firn[p] as f32;
    let wide = soft(&many(CELLS * CELLS, |c| metres(told[middle(c)] as usize)), 20.0);
    let line = |p: usize| if firn[p] < AFAR { metres(p) } else { at(&wide, p) };
    // Where summer hardly thaws the shores, snow lies down to the sea, and glaciers end because they break off: they tell of a line in the Dry Valleys alone.
    let sure = many(f.len(), |k| (if valley[f[k].p] { 1.0 } else { part((f[k].warm + LAPSE * f[k].height) / 4.0) }) * part(2.0 - away(f[k].p, &ice) / 490.0));
    every(&mut f, |k, s| (s.woods, s.snow) = (edge[k][0] - at(&short, s.p), held(edge[k][1], line(s.p), sure[k], away(s.p, &ice) < 4.0 * KM, s.warm + LAPSE * s.height)));
    for l in edits::of(edits, "erupts") { for (n, k) in known.around(l, 1).enumerate() { f[k].woods -= [15.0, 30.0, 15.0][n / 3] * [15.0, 30.0, 15.0][n % 3] } }
    // None lasts among trees, and what comes near a cold sea lies down to it.
    every(&mut f, |_, s| { s.snow = s.snow.max(s.woods + 500.0); s.snow -= 300.0 * part((350.0 - s.snow) / 150.0) });

    let (plants, fray, open) = (book::<u8>(e, "climate-plants"), book::<i8>(e, "climate-fray"), edits::of(edits, "open").map(Open::of).collect::<Vec<_>>());
    let fray = |k: usize| fray[k] as f32 / 32.0;
    let chosen = |k: usize, s: &Spot, mut share: Share| {
        for o in &open { share[o.kind as usize] += o.bears(s, fray(k), rocks[s.p]) }
        suited(&share, s, fray(k))
    };
    // What grows on each pixel with land, and in what climate.
    let grows = |k: usize| marks[k] & (DRY | ICY) == DRY;
    let now = many(count, |k| if grows(k) { terms(&wooded(&f[k])) } else { [0.0; 6] });
    let mut own = many(count, |k| if grows(k) { let s = wooded(&f[k]); chosen(k, &s, mapped(&s, &plants[6 * k..])) } else { SEA });
    let bearing: Vec<usize> = (0..count).filter(|&k| own[k] != SEA).collect();
    let model = Model::new(&(0..Model::SIZE).map(|n| { let k = bearing[n * bearing.len() / Model::SIZE]; (now[k], own[k]) }).collect::<Vec<_>>());
    // Lone islands that the map of plants leaves out bear what the likest climates do. Gaps along a coast are filled from beside them.
    let mut told = vec![false; AREA];
    for &k in &bearing { told[f[k].p] = true }
    let near = grid::closest(|p| told[p], MAP, MAP);
    for k in (0..count).filter(|&k| grows(k) && away(f[k].p, &near) > 4.0 * KM) {
        own[k] = suited(&model.ask(&now[k], &mut (now[k], f32::MAX)), &wooded(&f[k]), fray(k));
    }
    known.maps(&f, &own)
}
