//! Puts the rivers right that `lakes` left. The radar's mask of water has gaps where great ones run, and hardly tells of any where it saw them under ice. Pictures
//! from space fill both. And what is narrow there goes, canals and rivers of which it saw dashes, as those are drawn as lines where water gathers.
use super::{edits::{self, Edit}, grid::{self, Bits, tents}, ground::*, lakes::{self, Book}, store};
use std::{array::from_fn, collections::{BTreeMap, HashMap}, sync::OnceLock};

/// Samples about a patch on which its own depend, and to a side of both.
const RIM: usize = 192;
const W: usize = N + 2 * RIM;
/// Samples about the cells of a gap in the course of a great river in which its arms are looked for.
const REACH: usize = 124;
/// Samples from all water of the mask beyond which it tells nothing, so that ponds are taken too.
const BARE: usize = 24;
/// Degrees north from where on the mask may lack any water, for the radar saw it under ice, and from where no small one is people's.
const COLD: f64 = 50.0;
const FAR: f64 = 58.0;
/// South, north, west and east of Greenland, and the codes up to which ice stands in fjords. No river there is 33 samples wide.
const GREENLAND: [f64; 4] = [59.0, 84.0, -74.0, -10.0];
const FLOES: u16 = ZERO + 10 * UNIT as u16;
/// Steps from the sea within which new water is part of it, and codes over the sea that this may lie.
const TIDE: u32 = 96;
const HIGH: u16 = 12;
/// Samples that new water has at least.
const FEW: usize = 12;
/// The year from which on a dam closed after the radar flew, and pictures may show more of the river than of the reservoir.
const NEW: i32 = 2003;

/// A patch, and where satellites saw land there and at least 50, 75 and 95 of a hundred pictures show water, once that is asked for.
struct Own { own: Masked, seen: OnceLock<[Bits; 4]> }
impl Own {
    fn seen(&self, e: &Earth) -> &[Bits; 4] {
        self.seen.get_or_init(|| {
            let ([x, y], n) = (self.own.at, N as i32);
            let wet = e.wet(x * n, y * n, (x + 1) * n, (y + 1) * n);
            let [half, most, all] = [50, 75, 95].map(|least| Bits::of(&wet, N, |v| v >= least));
            [masked(self.own.first.as_deref(), LAND), half, most, all]
        })
    }
}
/// Where a kind lies in the window of a patch.
fn lies(nine: [&Own; 9], kind: u8) -> Bits { rimmed(nine.map(|o| &o.own.kinds[kind as usize]), RIM) }

struct Rule<'a> {
    e: &'a Earth, book: &'a Book,
    /// Cells of 8 samples in which the course of a great river has no water of the mask, as row << 16 | column.
    gaps: Vec<u32>,
    /// Runs of such cells where ice lies over 50 m thick about Greenland, by row: that, the first column and the one past the last.
    ice: Vec<u16>,
    /// Boxes where pictures show other water than that of rivers, and reservoirs that no book knows.
    flood: Vec<[f64; 4]>, dammed: Vec<[i32; 2]>,
}
/// The water that the mask lacks, what of it is a fjord that was full of ice, the lake of the book that each sample lies in, and the codes there.
struct Found { new: Bits, fjord: Bits, owner: Vec<u32>, code: Vec<u16> }

/// Does the patches `due` and lays those that it changes.
pub fn run(e: &mut Earth, book: &Book, edits: &[Edit], due: &[usize]) {
    let done = {
        let (e, books) = (&*e, "source/earth/books");
        let rule = Rule {
            e, book,
            gaps: store::read(&e.root, "channels-gaps").expect(books), ice: store::read(&e.root, "channels-ice").expect(books),
            flood: edits::of(edits, "flood").map(|l| from_fn(|k| l.number(k))).collect(),
            dammed: edits::of(edits, "dammed").map(|l| e.cell(l.number(0), l.number(1)).map(|v| v as i32)).collect(),
        };
        sweep(due, |x, y| Own { own: Masked::new(e, x, y), seen: OnceLock::new() }, |key, nine| rule.right(key, nine))
    };
    e.lay(done.into_iter().flatten().collect());
}

impl Rule<'_> {
    fn right(&self, key: usize, nine: [&Own; 9]) -> Option<(usize, Change)> {
        let (x, y) = place(key);
        let middle = self.e.globe((x as f64 + 0.5) * N as f64, (y as f64 + 0.5) * N as f64);
        let (was, far, corner) = (lies(nine, RIVER), middle[0] > FAR, [x, y].map(|v| v * N as i32 - RIM as i32));
        let found = self.gaps(nine, middle, corner, &was);
        let river = found.as_ref().map_or_else(|| was.clone(), |f| Bits::mix([&was, &f.new], |[w, n]| w | n));
        if !river.any() { return None }
        let kept = broad(&river);
        let less = Bits::mix([&was, &kept], |[w, k]| w & !k).within(RIM);
        let mut out = Vec::new();
        if let Some(mut f) = found {
            if !far { f.new = Bits::mix([&f.new, &kept], |[n, k]| n & k) }
            if f.new.within(RIM).any() { out = self.filled(nine, corner, f, kept, &was, far) }
        }
        if out.is_empty() && !less.any() { return None }
        let (p, mut told) = (nine[4].own.patch.as_ref()?, Change::default());
        let new: HashMap<usize, u16> = out.iter().map(|o| (o.0, o.1)).collect();
        for (a, code, kind) in out { told.add(a, code, kind) }
        for a in less.each() { told.add(a, new.get(&a).copied().unwrap_or_else(|| p.code(a)), LAND) }
        Some(self.e.change(key, &[told]))
    }

    /// The water that the mask lacks about the courses of great rivers, and anywhere in the north, on a patch and its rim.
    fn gaps(&self, nine: [&Own; 9], [lat, lon]: [f64; 2], corner: [i32; 2], river: &Bits) -> Option<Found> {
        let within = |b: &[f64; 4]| b[0] < lat && lat < b[1] && b[2] < lon && lon < b[3];
        let cold = lat > COLD;
        if self.flood.iter().any(within) { return None }
        let mut line = Bits::new(W + 2 * RIM, W + 2 * RIM);
        let ([left, low], cells) = (corner.map(|v| (v - RIM as i32) / 8), line.w as i32 / 8);
        for r in low.max(0)..low + cells {
            let from = |c: i32| self.gaps.partition_point(|&g| g < (r as u32) << 16 | c.clamp(0, 65535) as u32);
            for g in &self.gaps[from(left)..from(left + cells)] {
                let (i, j) = (8 * ((g & 65535) as i32 - left) as usize, 8 * (r - low) as usize);
                for j in j..j + 8 { line.fill(j, i, i + 8) }
            }
        }
        if !cold && !line.any() { return None }
        let near = line.grown(REACH).within(RIM);
        let seen = |k: usize, rim: usize| rimmed(nine.map(|o| &o.seen(self.e)[k]), rim);
        let (land, bare) = (lies(nine, LAND), seen(0, RIM));
        let mut out = Bits::mix([&land, &bare, &seen(1, RIM), &near], |[l, b, w, n]| l & b & w & if cold { !0 } else { n });
        if !out.any() || !out.within(RIM).any() && !river.within(RIM).any() { return None }
        let mut code = vec![0; W * W];
        codes(nine.map(|o| o.own.patch.as_deref()), &Bits::mix([&out.grown(9), river, &lies(nine, LAKE)], |[o, r, l]| o | r | l), &mut code);
        if lat > FAR {
            // Pictures take shade on slopes for water.
            let level = ranged(&code, &out, 2, |_, least, most| most - least <= 30 * UNIT as u16).grown(2);
            out = Bits::mix([&out, &level], |[o, l]| o & l);
        }
        // Reservoirs that most pictures show, and newer ones but for the river.
        let (owner, mut last) = (self.book.owner(corner[0], corner[1], W, W), (0, false, false));
        for a in out.clone().each() {
            let n = owner[a];
            if n != last.0 { let made = n > 0 && self.book.made(n); last = (n, made, made && self.book.fact(n).year < NEW) }
            if last.2 || last.1 && !near.has(a) { out.unset(a) }
        }
        for at in &self.dammed {
            let [i, j] = [0, 1].map(|c| [-128, 128].map(|by| (at[c] - corner[c] + by).clamp(0, W as i32) as usize));
            for a in (j[0]..j[1]).flat_map(|j| (i[0]..i[1]).map(move |i| j * W + i)) { out.unset(a) }
        }
        if !cold { lost(&mut out, &line) }
        // Shade on slopes again: water keeps to the lowest ground, though where the book has a lake its ice may be rough, and one that pictures often show may lie
        // level above a valley. What hugs a reservoir that is a valley again belongs to it.
        let steep = ranged(&code, &out, 8, |own, least, _| own - least > 10 * UNIT as u16);
        let (hug, often) = (Bits::mix([&bare, &land], |[b, l]| !b & l).grown(3), seen(2, RIM));
        let told = (!cold).then(|| {
            let water = Bits::mix([&seen(0, RIM + 64)], |[b]| !b).grown(BARE).within(64);
            Bits::mix([&river.grown(1), &water], |[r, w]| r | !w)
        });
        let green = within(&GREENLAND).then(|| (self.iced(corner), lies(nine, SEA).grown(1), out.shrunk(16)));
        let (mut new, mut fjord) = (Bits::new(W, W), Bits::new(W, W));
        for p in out.parts(true) {
            let part = |of: usize| of as f64 / p.len() as f64;
            if p.len() < FEW || told.as_ref().is_some_and(|t| count(t, &p) == 0) || part(count(&hug, &p)) >= 0.05 { continue }
            let mut z: Vec<f32> = p.iter().map(|&a| code[a as usize] as f32).collect();
            let middle = grid::median(&mut z);
            let flat = part(z.iter().filter(|&&z| (z - middle).abs() <= 4.0 * UNIT as f32).count()) > 0.6;
            let lake = part(p.iter().filter(|&&a| self.lake(owner[a as usize])).count()) > 0.5;
            if part(count(&steep, &p)) >= if !lake { 0.25 } else if flat && part(count(&often, &p)) > 0.5 { 2.0 } else { 0.6 } { continue }
            let mut full = false;
            if let Some((ice, sea, wide)) = &green {
                if part(count(ice, &p)) >= 0.5 { continue }
                full = count(sea, &p) > 0 && (count(wide, &p) > 0 || part(z.iter().filter(|&&z| z > FLOES as f32).count()) < 0.5);
            }
            for &a in &p { new.set(a as usize); if full { fjord.set(a as usize) } }
        }
        new.any().then(|| Found { new, fjord, owner, code })
    }
    /// Whether a number of the book is that of a natural lake.
    fn lake(&self, n: u32) -> bool { n > 0 && !self.book.made(n) }
    /// Where thick ice lies in a window of Greenland.
    fn iced(&self, corner: [i32; 2]) -> Bits {
        let (mut out, [x, y]) = (Bits::new(W, W), corner.map(|v| v / 8));
        let at = |v: u16, from: i32| 8 * (v as i32 - from).clamp(0, W as i32 / 8) as usize;
        let first = self.ice.as_chunks::<3>().0.partition_point(|r| (r[0] as i32) < y);
        for &[row, from, to] in self.ice.as_chunks::<3>().0[first..].iter().take_while(|r| (r[0] as i32) < y + W as i32 / 8) {
            for j in 0..8 { out.fill(at(row, y) + j, at(from, x), at(to, x)) }
        }
        out
    }

    /// What becomes of new water: samples of the patch, with their codes and kinds.
    fn filled(&self, nine: [&Own; 9], corner: [i32; 2], f: Found, mut kept: Bits, was: &Bits, far: bool) -> Vec<(usize, u16, u8)> {
        let (Found { new, fjord, owner, mut code }, sea, lakes) = (f, lies(nine, SEA), lies(nine, LAKE));
        let old = Bits::mix([was, &kept], |[w, k]| w & k);
        // The tide covers these for half of the time or more, and what lies higher beside them.
        let low = such(&new, |a| code[a] <= ZERO + HIGH);
        let mut flat = Bits::new(W, W);
        low.spread(Bits::mix([&sea, &low.grown(1)], |[s, l]| s & l).each().map(|a| a as u32).collect(), TIDE, |a, _| flat.set(a));
        let beside = such(&Bits::mix([&new, &flat.grown(12)], |[n, f]| n & f), |a| code[a] <= ZERO + 2 * HIGH);
        flat = Bits::mix([&flat, &beside, &fjord], |[l, b, f]| l | b | f);
        let mut lake = such(&Bits::mix([&new, &flat], |[n, f]| n & !f), |a| self.lake(owner[a]));
        self.joined(&mut lake, &mut kept, &mut code, [&lakes, &Bits::mix([&lies(nine, LAND), &new], |[l, n]| l & !n)], &owner, corner);
        let mut river = Bits::mix([&new, &lake], |[n, l]| n & !l);
        if far {
            // Part of a lake is what lies as high and along it, and hardly along a river.
            let (all, by) = (Bits::mix([&lakes, &lake], |[a, b]| a | b), old.grown(1));
            let shore = all.grown(1);
            for p in Bits::mix([&river, &flat], |[r, f]| r & !f).parts(true) {
                let beside = |a: usize| grid::around(a, W, W).filter(|&b| all.has(b)).map(|b| code[b]).max();
                let high: Vec<u16> = p.iter().filter(|&&a| shore.has(a as usize)).filter_map(|&a| beside(a as usize)).collect();
                let (Some(&least), Some(&most)) = (high.iter().min(), high.iter().max()) else { continue };
                if most - least > UNIT as u16 || high.len() as f64 <= 0.3 * long(&p) as f64 || high.len() <= 2 * count(&by, &p) { continue }
                if 10 * p.iter().filter(|&&a| code[a as usize].abs_diff(most) <= 3 * UNIT as u16).count() <= 9 * p.len() { continue }
                for &a in &p { code[a as usize] = most; river.unset(a as usize); lake.set(a as usize) }
            }
        }
        // Pools are about as wide as long, touch no river and are seen as a whole.
        let (by, mut still) = (Bits::mix([&old, &flat], |[o, f]| o | f).grown(1), Vec::new());
        for p in Bits::mix([&river, &flat], |[r, f]| r & !f).parts(true) {
            let side = long(&p);
            if side < RIM && 10 * p.len() > 3 * side * side && count(&by, &p) == 0 {
                let level = grid::median(&mut p.iter().map(|&a| code[a as usize] as f32).collect::<Vec<_>>()) as u16;
                still.extend(p.iter().map(|&a| (a as usize, level)));
            } else { for &a in &p { if !kept.has(a as usize) { river.unset(a as usize) } } }
        }
        // A river comes down to the sea along its own way: 4 m on the last kilometre.
        let (mut up, mouth) = (vec![0u8; W * W], Bits::mix([&sea, &flat, &river.grown(1)], |[s, f, r]| (s | f) & r));
        river.spread(mouth.each().map(|a| a as u32).collect(), 254, |a, step| up[a] = step as u8);
        let own = |a: usize| (RIM..W - RIM).contains(&(a % W)) && (RIM..W - RIM).contains(&(a / W));
        let at = |a: usize| (a / W - RIM) * N + a % W - RIM;
        let mut out = Vec::new();
        leveled(&code, &old, &river, &rimmed(nine.map(|o| &o.seen(self.e)[3]), RIM), own, |a, level| {
            let most = if up[a] > 0 { ZERO + up[a] as u16 * up[a] as u16 / 16 } else { u16::MAX };
            out.push((at(a), level.min(most), RIVER));
        });
        out.extend(lake.each().map(|a| (a, code[a])).chain(still).filter(|a| own(a.0)).map(|(a, code)| (at(a), code, LAKE)));
        out.extend(flat.each().filter(|&a| own(a)).map(|a| (at(a), 0, SEA)));
        out
    }

    /// Lays each piece of what lakes lack as high as those parts of its lake that lie about as high as the radar saw it, for the book has chains of lakes as one. But if
    /// it saw a pit in the ice, as high as the part beside it. One that slopes is a chain of pools where the radar's own heights are level, or else a river, which is
    /// `kept` however narrow it is.
    fn joined(&self, lake: &mut Bits, kept: &mut Bits, code: &mut [u16], [lakes, land]: [&Bits; 2], owner: &[u32], corner: [i32; 2]) {
        let (mut left, mut heights) = (lake.clone(), HashMap::<u32, BTreeMap<u16, usize>>::new());
        for first in lake.clone().each() {
            if !left.has(first) { continue }
            left.unset(first);
            let (n, mut p, mut rim, mut k) = (owner[first], vec![first as u32], Vec::new(), 0);
            while k < p.len() {
                for b in grid::around(p[k] as usize, W, W) {
                    if left.has(b) && owner[b] == n { left.unset(b); p.push(b as u32) } else if !lake.has(b) { rim.push(b) }
                }
                k += 1;
            }
            rim.sort_unstable();
            rim.dedup();
            if slopes(code, &p) {
                let [x, y, w, h] = extent(&p);
                let (at, mut ice) = (|a: u32| (a as usize / W - y) * w + a as usize % W - x, vec![i32::MIN; w * h]);
                for &a in &p {
                    let own = self.book.radar.at(corner[0] + (a as usize % W) as i32, corner[1] + (a as usize / W) as i32);
                    ice[at(a)] = if own > 0 { own } else { code[a as usize] } as i32;
                }
                let levels = lakes::pooled(&p.iter().map(|&a| ice[at(a)]).collect::<Vec<_>>(), true);
                if levels.is_empty() { for &a in &p { lake.unset(a as usize); kept.set(a as usize) } continue }
                let level = lakes::stood(&ice, w, |k| ice[k] != i32::MIN, &levels);
                for &a in &p { code[a as usize] = level[at(a)] as u16 }
                continue;
            }
            let mut stand = grid::median(&mut p.iter().map(|&a| code[a as usize] as f32).collect::<Vec<_>>());
            let mut beside: Vec<f32> = rim.iter().filter(|&&b| lakes.has(b) && owner[b] == n).map(|&b| code[b] as f32).collect();
            let mut shore: Vec<f32> = rim.iter().filter(|&&b| land.has(b)).map(|&b| code[b] as f32).collect();
            if !beside.is_empty() {
                // What is but a sliver along its shore stands as high in any case.
                let level = grid::median(&mut beside);
                if p.len() < FEW || !shore.is_empty() && stand < level && level <= grid::percentile(&mut shore, 10.0) + UNIT as f32 { stand = level }
            }
            let all = heights.entry(n).or_insert_with(|| {
                let (b, mut out) = (self.book.bounds[n as usize], BTreeMap::new());
                let part = |c: usize| (b[c] - corner[c]).clamp(0, W as i32) as usize..(b[c + 2] + 1 - corner[c]).clamp(0, W as i32) as usize;
                for a in part(1).flat_map(|j| part(0).map(move |i| j * W + i)) { if lakes.has(a) && owner[a] == n { *out.entry(code[a]).or_default() += 1 } }
                out
            });
            let near = || all.iter().filter(|(c, _)| (**c as f32 - stand).abs() <= 4.0 * UNIT as f32);
            let many: usize = near().map(|c| c.1).sum();
            if many > 20 {
                // The middle one, or that between the middle two.
                let nth = |mut k: usize| *near().find(|c| { let own = k < *c.1; if !own { k -= c.1 } own }).unwrap().0 as f32;
                stand = 0.5 * (nth((many - 1) / 2) + nth(many / 2));
            }
            for &a in &p { code[a as usize] = stand as u16 }
        }
    }
}

/// How many of some samples a mask holds, and those of a mask for which it is so.
fn count(m: &Bits, p: &[u32]) -> usize { p.iter().filter(|&&a| m.has(a as usize)).count() }
fn such(m: &Bits, is: impl Fn(usize) -> bool) -> Bits { let mut out = m.clone(); for a in m.each() { if !is(a) { out.unset(a) } } out }
/// The box about some samples: its first column and row, and how many of them it has. And the longer of its sides.
fn extent(p: &[u32]) -> [usize; 4] {
    let mut b = [usize::MAX, usize::MAX, 0, 0];
    for &a in p { let (i, j) = (a as usize % W, a as usize / W); b = [b[0].min(i), b[1].min(j), b[2].max(i + 1), b[3].max(j + 1)] }
    [b[0], b[1], b[2] - b[0], b[3] - b[1]]
}
fn long(p: &[u32]) -> usize { let b = extent(p); b[2].max(b[3]) }

/// Whether half of a piece spans over 4 m, evened out over 17 samples.
fn slopes(code: &[u16], p: &[u32]) -> bool {
    let (least, most) = p.iter().map(|&a| code[a as usize]).fold((u16::MAX, 0), |(l, m), c| (l.min(c), m.max(c)));
    if most - least <= 4 * UNIT as u16 { return false }
    let [x, y, w, h] = extent(p);
    let at = |a: u32| (a as usize / W - y) * w + a as usize % W - x;
    let (mut own, mut high) = (vec![0f64; w * h], vec![0f64; w * h]);
    for &a in p { (own[at(a)], high[at(a)]) = (1.0, (code[a as usize] - least) as f64) }
    let [own, high] = [own, high].map(|v| grid::sums(|k| v[k], w, h, 8));
    let mut mean: Vec<f32> = p.iter().map(|&a| (high[at(a)] / own[at(a)]) as f32).collect();
    grid::percentile(&mut mean, 75.0) - grid::percentile(&mut mean, 25.0) > 4.0 * UNIT as f32
}

/// Takes away broad water that goes on where the look about the courses ends, and holds nothing of them: a lake beside the river, or a flood.
fn lost(out: &mut Bits, line: &Bits) {
    let (look, line, cores) = (line.grown(REACH - 4).within(RIM), line.within(RIM), out.shrunk(2).parts(true));
    let gone: Vec<bool> = cores.iter().map(|p| p.len() >= count(&look, p) + 20 && count(&line, p) == 0).collect();
    if !gone.contains(&true) { return }
    // The rest goes with the nearest of it, by cells of eight samples.
    let (mut cells, at) = (vec![0u8; W * W / 64], |a: usize| a / W / 8 * (W / 8) + a % W / 8);
    for (p, &gone) in cores.iter().zip(&gone) { for &a in p { cells[at(a as usize)] = 1 + gone as u8 } }
    let near = grid::nearest(|c| cells[c] > 0, W / 8, W / 8).1;
    for a in out.clone().each() { if cells[near[at(a)] as usize] == 2 { out.unset(a) } }
}

/// What of the water of rivers lies in a channel more than three samples wide and no mere pool, or in an arm of one that does not go far, or farther where such
/// channels are many.
fn broad(river: &Bits) -> Bits {
    let wide = river.opened();
    let wide = wide.many(&wide, 16, 100);
    let (mut out, mut far) = (wide.clone(), Bits::new(W, W));
    river.spread(wide.each().map(|a| a as u32).collect(), 96, |a, step| if step <= 48 { out.set(a) } else { far.set(a) });
    Bits::mix([&out, &wide.many(&far, 48, 377)], |[o, f]| o | f)
}

/// The samples of a mask for which it is so by their codes, the least and the greatest within `r` of each. `r` is a power of two up to 16.
fn ranged(code: &[u16], of: &Bits, r: usize, is: impl Fn(u16, u16, u16) -> bool) -> Bits {
    let (w, h, s, mut out) = (of.w, of.h, of.w / 64, Bits::new(of.w, of.h));
    // What each row about has for the word at hand, by its number.
    let mut rows = vec![(usize::MAX, [0u16; 64], [0u16; 64]); 64];
    for k in 0..s { for j in 0..h {
        let v = of.a[j * s + k];
        if v == 0 { continue }
        let (mut least, mut most) = ([u16::MAX; 64], [0u16; 64]);
        for y in j.saturating_sub(r)..(j + r + 1).min(h) {
            let (at, line, row) = (64 * k, &code[y * w..][..w], &mut rows[y % 64]);
            if row.0 != k * h + y {
                let inside = at >= r && at + 96 - r <= w;
                let a: [u16; 96] = if inside { *line[at - r..].first_chunk().unwrap() } else { from_fn(|i| line[(at + i).saturating_sub(r).min(w - 1)]) };
                let (mut low, mut high, mut by) = (a, a, 1);
                while by < 2 * r {
                    let (l, h) = (low, high);
                    for (i, (l, h)) in l[by..].iter().zip(&h[by..]).enumerate() { low[i] = low[i].min(*l); high[i] = high[i].max(*h) }
                    by *= 2
                }
                for i in 0..64 { row.1[i] = low[i].min(a[i + 2 * r]); row.2[i] = high[i].max(a[i + 2 * r]) }
                row.0 = k * h + y;
            }
            for i in 0..64 { least[i] = least[i].min(row.1[i]); most[i] = most[i].max(row.2[i]) }
        }
        let own: &[u16; 64] = code[j * w + 64 * k..].first_chunk().unwrap();
        out.a[j * s + k] = v & (0..64).fold(0, |m, i| m | (is(own[i], least[i], most[i]) as u64) << i);
    } }
    out
}

/// Tells the codes of new water, as even as that of a river, from what the radar saw there and of the water beside it. Far from that they keep within a metre of what it
/// saw close by, on the mean, but where pictures nearly always show water they may lie lower: a glacier stood there, or a bank. Each body of water by itself, with what lies
/// within four samples of it, or a lake would take part of its level from water across a ridge.
fn leveled(code: &[u16], old: &Bits, new: &Bits, often: &Bits, own: impl Fn(usize) -> bool, mut tell: impl FnMut(usize, u16)) {
    let (all, unit) = (Bits::mix([old, new], |[o, n]| o | n), UNIT as f32);
    for body in all.grown(2).parts(true) {
        if !body.iter().any(|&a| new.has(a as usize) && own(a as usize)) { continue }
        // Masks of its own, from a whole word on.
        let [x, y, w, h] = extent(&body);
        let (x, w) = (x / 64 * 64, (x + w).next_multiple_of(64) - x / 64 * 64);
        let (at, to) = (|a: usize| (y + a / w) * W + x + a % w, |a: usize| (a / W - y) * w + a % W - x);
        let (mut mine, mut fresh, mut ask, mut base) = (Bits::new(w, h), Bits::new(w, h), Bits::new(w, h), 0.0);
        for a in body.iter().map(|&a| a as usize).filter(|&a| all.has(a)) {
            mine.set(to(a));
            base = code[a] as f32;
            if new.has(a) { fresh.set(to(a)); if own(a) { ask.set(to(a)) } }
        }
        // The weights of 64 samples, of which water beside it has four times as much, and their codes over that of one of them.
        let some = |k: usize| -> [[f32; 64]; 2] {
            let (m, n, code) = (mine.a[k], fresh.a[k], code[at(64 * k)..].first_chunk::<64>().unwrap());
            [from_fn(|i| (m >> i & 1) as f32 * 4.0 - (n >> i & 1) as f32 * 3.0), from_fn(|i| code[i] as f32 - base)]
        };
        let [mut far, mut off, mut even] = [(); 3].map(|_| vec![0f32; w * h]);
        let about = Bits::mix([&mine, &ask.grown(32)], |[m, a]| m & a);
        tents(&mine, &about, 16, |k| {
            let [f, z] = some(k);
            [f, from_fn(|i| f[i] * z[i]), from_fn(|i| if f[i] > 1.0 { f[i] } else { 0.0 })]
        }, |k, [f, z, old]| {
            far[k] = z / f;
            off[k] = unit * (1.0 + 40.0 * old / f);
        });
        tents(&mine, &ask, 16, |k| {
            let ([f, z], far) = (some(k), far[64 * k..].first_chunk::<64>().unwrap());
            [f, from_fn(|i| f[i] * z[i].max(far[i] - 8.0).min(far[i] + 8.0))]
        }, |k, [f, z]| even[k] = z / f);
        tents(&mine, &ask, 4, |k| {
            let ([f, z], often) = (some(k), often.a[at(64 * k) / 64]);
            [f, from_fn(|i| f[i] * z[i]), from_fn(|i| f[i] * (often >> i & 1) as f32)]
        }, |k, [f, z, often]| {
            let (near, sure) = (z / f, (2.0 * often / f - 1.0).clamp(0.0, 1.0));
            tell(at(k), (base + even[k].max(near - off[k] - 40.0 * unit * sure).min(near + off[k])).round() as u16);
        });
    }
}
