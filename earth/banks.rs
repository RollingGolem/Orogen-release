//! Lets no lake or river stand over its banks. Low ground beside broad water is a slip of the survey and rises. Water that stands over most of its banks, as where the
//! radar saw the tops of trees over it, sinks between them, a lake as a whole. And lets no two waters touch at different heights, but where a river falls: samples of
//! 64 m miss the narrow land between lakes. Rivers come down in rapids where only a dam that is gone, or a glacier, left a step.
use super::{edits::{self, Edit}, grid::{self, Bits, Runs, tents}, ground::*};
use std::{array::from_fn, collections::BTreeMap};

/// Samples about a patch that it must know to see all of what spans fewer than `LONG`, and to a side of both.
const RIM: usize = 320;
const W: usize = N + 2 * RIM;
const LONG: usize = 240;
/// Samples from broad water within which low ground is a slip, and samples of a river that the radar saw at another time than the rest.
const NEAR: usize = 8;
const FEW: usize = 100;
/// Samples to a side of the blocks in which the banks of rivers are counted, and such blocks to a row, in whole words of a mask.
const BLOCK: usize = 4;
const ROW: usize = (W / BLOCK).next_multiple_of(64);
/// Codes that water leaps from a sample to the next at a fall, samples along the brink of small and of the widest falls, and those that a river goes on at least above
/// one.
const FALL: i32 = 6 * UNIT;
const SHORT: usize = 6;
const WIDEST: usize = 80;
const POND: f32 = 30.0;
/// How far water may leap where no fall is, and by how much a sample it comes down there instead.
const STEEP: i32 = 3 * UNIT;
const EASY: i32 = UNIT / 2;

/// The higher of two samples beside each other, then the lower.
type Pair = [usize; 2];
/// The codes about a patch, and which samples are what.
struct Waters { code: Vec<u16>, sea: Bits, lake: Bits, river: Bits }

/// Does the patches `due` and lays those that it changes.
pub fn run(e: &mut Earth, edits: &[Edit], due: &[usize]) {
    let done = {
        let e = &*e;
        let places = |verb, k: usize| edits::of(edits, verb).map(|l| e.cell(l.number(k), l.number(k + 1))).collect::<Vec<_>>();
        let falls = [places("stood", 1), places("fall", 0)];
        sweep(due, |x, y| Masked::new(e, x, y), |key, nine| lower(e, key, nine, &falls))
    };
    e.lay(done.into_iter().flatten().collect());
}

/// `falls` are the true ones that reservoirs have drowned, then those that stand, by column and row.
fn lower(e: &Earth, key: usize, nine: [&Masked; 9], falls: &[Vec<[f64; 2]>; 2]) -> Option<(usize, Change)> {
    let own = nine[4].patch.as_deref()?;
    let [sea, lake, river] = [SEA, LAKE, RIVER].map(|k| rimmed(nine.map(|o| &o.kinds[k as usize]), RIM));
    let was = Bits::mix([&lake, &river], |[l, r]| l | r);
    if !was.within(RIM).any() { return None }
    thread_local!(static CODE: Zeros<u16> = const { Zeros::new(Vec::new()) });
    let need = was.grown(NEAR + 1);
    let mut w = Waters { code: zeros(&CODE, W * W), sea, lake, river };
    codes(nine.map(|o| o.patch.as_deref()), &need, &mut w.code);
    w.evened();  // Or dikes would run through one that the radar saw at several heights.
    w.parted();
    for a in Bits::mix([&w.lake, &w.sea.grown(1)], |[l, s]| l & s).each() { if w.code[a] > ZERO + 2 * UNIT as u16 { w.lake.unset(a); w.code[a] += 2 } }
    let mut banks = Bits::mix([&was, &w.lake, &w.river], |[b, l, r]| b & !l & !r);
    if w.river.any() {
        let (x, y) = place(key);
        let near = |f: &[f64; 2]| {
            let f = [f[0] - (x as f64 * N as f64 - RIM as f64), f[1] - (y as f64 * N as f64 - RIM as f64)];
            f.iter().all(|v| (-(WIDEST as f64)..(W + WIDEST) as f64).contains(v)).then_some(f)
        };
        let [drowned, standing] = [0, 1].map(|n| falls[n].iter().filter_map(near).collect::<Vec<_>>());
        // The water that satellites saw at a sample, or 0.
        let first = |a: usize| {
            let (i, j) = (a % W + N - RIM, a / W + N - RIM);
            let k = j % N * N + i % N;
            nine[j / N * 3 + i / N].first.as_ref().filter(|p| p.kind(k) == LAKE || p.kind(k) == RIVER).map_or(0, |p| p.code(k) as i32)
        };
        w.matched();
        w.terraced(&first, &drowned);
        let bank = w.eased(&first, &[drowned, standing].concat());
        banks = Bits::mix([&banks, &bank], |[a, b]| a | b);
    }
    let rose = w.raised();
    let (lakes, fall) = w.settled();
    let excess = w.excess();
    // The waters less by how much they must sink, but none of them below the sea for that.
    let sunk = |a: usize, fall: f32| { let own = w.code[a] as i32; (own - (fall + 0.5) as i32).max(own.min(ZERO as i32)) as u16 };
    let level = |a: usize| sunk(a, if w.lake.has(a) { fall[lakes.at(a % W, a / W) as usize] } else { between(&excess, a) });
    let at = |a: usize| { let (i, j) = (a % W, a / W); (i.min(j) >= RIM && i.max(j) < W - RIM).then(|| (j - RIM) * N + i - RIM) };
    let mut told = Change::default();
    let mut tell = |k: usize, code: u16, kind: u8| if (own.code(k), own.kind(k)) != (code, kind) { told.add(k, code, kind) };
    for j in RIM..W - RIM { for &[from, to, part] in lakes.row(j) {
        for a in j * W + from as usize..j * W + to as usize { if let Some(k) = at(a) { tell(k, sunk(a, fall[part as usize]), LAKE) } }
    } }
    for a in w.river.each() { if let Some(k) = at(a) { tell(k, level(a), RIVER) } }
    // What was raised to the waters, and the banks between them, sinks with them.
    let edge = |a: usize, code: u16| {
        if !banks.has(a) { return code }
        around(a).into_iter().filter(|&b| w.lake.has(b) || w.river.has(b)).map(level).max().map_or(code, |top| code.min(top + 2))
    };
    let mut dry = Bits::mix([&was, &w.lake, &w.river], |[b, l, r]| b & !l & !r);
    for [a, water] in rose {
        if let Some(k) = at(a) { tell(k, edge(a, own.code(k).max(level(water) + 2)), if dry.has(a) { LAND } else { own.kind(k) }) }
        dry.unset(a);
    }
    for a in dry.each() { if let Some(k) = at(a) { tell(k, edge(a, w.code[a]), LAND) } }
    for k in (0..need.a.len()).filter(|&k| need.a[k] != 0) { w.code[64 * k..][..64].fill(0) }
    CODE.set(w.code);
    if told.at.is_empty() { None } else { Some(e.change(key, &[told])) }
}

/// The samples beside one, by its sides, and by its corners too. At the edges the sample itself stands for those beyond.
fn sides(a: usize) -> [usize; 4] {
    [if a % W > 0 { a - 1 } else { a }, if (a + 1) % W > 0 { a + 1 } else { a }, if a >= W { a - W } else { a }, if a + W < W * W { a + W } else { a }]
}
fn around(a: usize) -> [usize; 8] {
    let ([west, east, south, north], row) = (sides(a), |a: usize| { let s = sides(a); [s[0], s[1]] });
    [row(south)[0], south, row(south)[1], west, east, row(north)[0], north, row(north)[1]]
}
fn middle(of: impl Iterator<Item = u16>) -> f32 { grid::median(&mut of.map(|c| c as f32).collect::<Vec<_>>()) }
/// Whether one of the true falls is near the middle of a line.
fn beside(falls: &[[f64; 2]], line: &[Pair]) -> bool {
    let n = 2.0 * line.len() as f64;
    let [x, y] = line.iter().flatten().fold([0.0, 0.0], |[x, y], &a| [x + (a % W) as f64 / n, y + (a / W) as f64 / n]);
    falls.iter().any(|f| (f[0] - x).hypot(f[1] - y) < WIDEST as f64)
}
/// The box about samples: the first column and row, and those past the last.
fn extent(of: impl Iterator<Item = usize>) -> [usize; 4] {
    of.fold([W, W, 0, 0], |b, a| [b[0].min(a % W), b[1].min(a / W), b[2].max(a % W + 1), b[3].max(a / W + 1)])
}
/// Whether water falls on and on along a line, from sample to sample.
fn rapids(line: &[Pair]) -> bool {
    let mut feet: Vec<usize> = line.iter().map(|p| p[1]).collect();
    feet.sort_unstable();
    5 * line.iter().filter(|p| feet.binary_search(&p[0]).is_ok()).count() > line.len()
}

impl Waters {
    fn wet(&self) -> Bits { Bits::mix([&self.lake, &self.river], |[l, r]| l | r) }
    fn land(&self, of: &Bits) -> Bits { Bits::mix([of, &self.lake, &self.river, &self.sea], |[o, l, r, s]| o & !l & !r & !s) }

    /// Gives each lake the commonest of its heights wherever it lies within a metre of that, but for those of which a patch may not see the whole. The lakes, and which of
    /// them it sees.
    fn evened(&mut self) -> (Runs, Vec<bool>) {
        let lakes = self.lake.runs(true);
        let mut all = vec![([usize::MAX, usize::MAX, 0, 0], [u16::MAX, 0]); lakes.count + 1];
        for j in 0..W { for &[from, to, part] in lakes.row(j) {
            let (from, to, (b, z)) = (from as usize, to as usize, &mut all[part as usize]);
            *b = [b[0].min(from), b[1].min(j), b[2].max(to), j + 1];
            *z = self.code[j * W + from..j * W + to].iter().fold(*z, |z, &c| [z[0].min(c), z[1].max(c)]);
        } }
        let whole: Vec<bool> = all.iter().map(|(b, _)| b[2] > 0 && (b[2] - b[0]).max(b[3] - b[1]) < LONG).collect();
        let uneven: Vec<bool> = all.iter().zip(&whole).map(|((_, z), w)| *w && z[0] < z[1]).collect();
        let runs = || (0..W).flat_map(|j| lakes.row(j).iter().map(move |r| (r[2] as usize, j * W + r[0] as usize..j * W + r[1] as usize)));
        let mut codes = vec![Vec::new(); all.len()];
        for (part, run) in runs() { if uneven[part] { codes[part].extend_from_slice(&self.code[run]) } }
        // Of two that are as common the higher.
        let commonest = |c: &mut Vec<u16>| { c.sort_unstable(); c.chunk_by(|a, b| a == b).max_by_key(|c| c.len()).map_or(0, |c| c[0]) };
        let level: Vec<u16> = codes.iter_mut().map(commonest).collect();
        for (part, run) in runs() { if uneven[part] { for c in &mut self.code[run] { if c.abs_diff(level[part]) <= UNIT as u16 { *c = level[part] } } } }
        (lakes, whole)
    }

    /// The pairs of neighbours in a mask of which one stands more than `least` over the other.
    fn touching(&self, of: &Bits, least: i32) -> Vec<Pair> {
        let (s, mut out) = (W / 64, Vec::new());
        for (k, &v) in of.a.iter().enumerate().filter(|(_, v)| **v != 0) {
            let own: &[u16; 64] = self.code[64 * k..].first_chunk().unwrap();
            for (b, by) in [(k, 1), (k + s, -1), (k + s, 0), (k + s, 1)] {
                // Bit by bit whether the neighbour is in the mask too, and lies at another height.
                let Some(&n) = of.a.get(b) else { continue };
                let n = match by {
                    1 => n >> 1 | if (b + 1) % s > 0 { of.a[b + 1] << 63 } else { 0 },
                    0 => n,
                    _ => n << 1 | if b % s > 0 { of.a[b - 1] >> 63 } else { 0 },
                };
                let at = (64 * b).wrapping_add_signed(by);
                let (true, Some(there)) = (v & n != 0, self.code[at..].first_chunk::<64>()) else { continue };
                let mut m = v & n & (0..64).fold(0, |m, i| m | ((own[i] != there[i]) as u64) << i);
                while m != 0 {
                    let i = m.trailing_zeros() as usize;
                    m &= m - 1;
                    let rise = own[i] as i32 - there[i] as i32;
                    if rise.abs() > least { out.push(if rise > 0 { [64 * k + i, at + i] } else { [at + i, 64 * k + i] }) }
                }
            }
        }
        out
    }
    /// Where waters touch at heights that differ by more than so many codes, line by line.
    fn lines(&self, of: &Bits, least: i32) -> Vec<Vec<Pair>> {
        let (pairs, mut line) = (self.touching(of, least), Bits::new(W, W));
        if pairs.is_empty() { return Vec::new() }
        for &a in pairs.iter().flatten() { line.set(a) }
        let runs = line.grown(1).runs(true);
        let mut out = vec![Vec::new(); runs.count];
        for p in pairs { out[runs.at(p[0] % W, p[0] / W) as usize - 1].push(p) }
        out
    }
    /// What hangs together by sides with a sample of a mask at nearly one height. `fresh` tells of each once that it was not seen before.
    fn pool(&self, of: &Bits, first: usize, mut fresh: impl FnMut(usize) -> bool) -> Vec<u32> {
        let (mut out, mut k) = (vec![first as u32], 0);
        fresh(first);
        while k < out.len() {
            let a = out[k] as usize;
            k += 1;
            for b in sides(a) {
                let level = self.code[a].abs_diff(self.code[b]) <= UNIT as u16;
                if level && of.has(b) && fresh(b) { out.push(b as u32) }
            }
        }
        out
    }

    /// Waters that touch along most of the shore of one are one, lakes with each other or with what counts as river, and stand at the level of the greater. Else a lake
    /// gets a bank between it and the next, and a river that runs beside it at another height.
    fn parted(&mut self) {
        let touching = |w: &Waters| { let mut pairs = w.touching(&w.wet(), UNIT); pairs.retain(|p| w.lake.has(p[0]) || w.lake.has(p[1])); pairs };
        let mut pairs = touching(self);
        if pairs.is_empty() { return }
        thread_local!(static NUMBER: Zeros<u32> = const { Zeros::new(Vec::new()) });
        let (mut number, mut pools) = (zeros(&NUMBER, W * W), vec![Vec::new()]);
        for &a in pairs.iter().flatten() {
            if number[a] > 0 { continue }
            let (own, lake) = (pools.len() as u32, self.lake.has(a));
            let fresh = |b: usize| { let new = number[b] == 0; number[b] = own; new };
            pools.push(self.pool(if lake { &self.lake } else { &self.river }, a, fresh));
        }
        let lake: Vec<bool> = pools.iter().map(|p| p.first().is_some_and(|&a| self.lake.has(a as usize))).collect();
        // The lesser first.
        let mut ends: Vec<([usize; 2], Pair)> = pairs.iter().map(|&[a, b]| {
            let [p, q] = [a, b].map(|a| number[a] as usize);
            if pools[p].len() > pools[q].len() { ([q, p], [b, a]) } else { ([p, q], [a, b]) }
        }).collect();
        ends.sort_unstable();
        for &a in pools.iter().flatten() { number[a as usize] = 0 }
        NUMBER.set(number);
        // The diagonals count as well, so a shore is met by three pairs a sample.
        let long = |shore: &[([usize; 2], Pair)]| shore.len() as f64 / (pools[shore[0].0[0]].len() as f64).sqrt();
        let mut shores: Vec<_> = ends.chunk_by(|a, b| a.0 == b.0).map(|c| (long(c), c)).filter(|c| c.0 > 3.0).collect();
        shores.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut whole: Vec<usize> = (0..pools.len()).collect();
        let mut level: Vec<u16> = pools.iter().map(|p| p.iter().min().map_or(0, |&a| self.code[a as usize])).collect();
        for (_, shore) in shores {
            let [a, b] = shore[0].0;
            let [here, there] = [0, 1].map(|n| middle(shore.iter().map(|s| self.code[s.1[n]])));  // How high the lesser stands there, and the greater.
            let (b, off, u) = (whole[b], (here - there).abs(), UNIT as f32);
            // A river that slopes down to a lake runs into it.
            let mean = || (pools[a].iter().map(|&a| self.code[a as usize] as f64).sum::<f64>() / pools[a].len() as f64) as f32;
            if whole[a] != a || a == b || off > 10.0 * u || !lake[a] && off <= 2.0 * u && 2.0 * u < 4.0 * (here - mean()).abs() { continue }
            let z = if lake[b] { level[b] } else { there as u16 };
            for k in 0..whole.len() { if whole[k] == a { (whole[k], level[k]) = (b, z) } }
        }
        let joined: Vec<usize> = (0..whole.len()).filter(|&k| whole[k] != k).collect();
        for &k in &joined { for &a in &pools[k] {
            let a = a as usize;
            self.code[a] = level[k];
            if lake[whole[k]] { self.lake.set(a); self.river.unset(a) } else { self.river.set(a); self.lake.unset(a) }
        } }
        if !joined.is_empty() { pairs = touching(self) }
        pairs.retain(|&[a, b]| self.lake.has(a) && self.lake.has(b) || self.code[a] as i32 - self.code[b] as i32 > 2 * UNIT);
        let mut high: Vec<usize> = pairs.iter().map(|p| p[0]).collect();
        high.sort_unstable();
        high.dedup();
        for a in high { self.lake.unset(a); self.river.unset(a); self.code[a] += 2 }
    }

    /// Gives a patch of river that stands higher or lower than the river around most of it the height of that.
    fn matched(&mut self) {
        let (mut left, mut few) = (self.river.clone(), Bits::new(W, W));
        for a in self.river.each() {
            if !left.has(a) { continue }
            let pool = self.pool(&self.river, a, |b| { let new = left.has(b); left.unset(b); new });
            if pool.len() < FEW { for a in pool { few.set(a as usize) } }
        }
        for part in few.parts(true) {
            let mut frame: Vec<usize> = part.iter().flat_map(|&a| around(a as usize)).filter(|&b| !few.has(b)).collect();
            let all = frame.len();
            frame.retain(|&b| self.river.has(b));
            if 2 * frame.len() <= all { continue }
            for a in part.into_iter().map(|a| a as usize) {
                let far = |b: usize| (b % W).abs_diff(a % W).pow(2) + (b / W).abs_diff(a / W).pow(2);
                self.code[a] = self.code[*frame.iter().min_by_key(|&&b| far(b)).unwrap()];
            }
        }
    }

    /// Puts right what stands beside a river at the height of a waterfall, along it. A drained reservoir has left water on the floor of its valley: that dries, or sinks to
    /// the river if it lies in the midst of it. The `falls` that are known stay, and those that the radar saw across a river, unless one is longer than any on Earth: then
    /// two surveys meet along it.
    fn terraced(&mut self, first: &dyn Fn(usize) -> i32, falls: &[[f64; 2]]) {
        let river = self.river.clone();
        for mut line in self.lines(&river, 2 * UNIT) {
            let steep: Vec<Pair> = line.iter().copied().filter(|&[a, b]| self.code[a] as i32 > self.code[b] as i32 + FALL).collect();
            if steep.len() <= 3 * SHORT { continue }
            let told = steep.iter().filter(|p| { let [a, b] = p.map(first); a > 0 && b > 0 && a - b > FALL / 2 }).count();
            let (real, mut least) = (2 * told >= steep.len() && steep.len() <= 3 * WIDEST, 2 * UNIT);
            // Its ends run out into gentler steps. Rapids fall from sample to sample, and only their steepest are looked at.
            if rapids(&line) { (line, least) = (steep, FALL) }
            if beside(falls, &line) { continue }
            let b = extent(line.iter().flatten().copied());
            let (x, y) = (b[0].saturating_sub(WIDEST), b[1].saturating_sub(WIDEST));
            let (w, h) = ((b[2] + WIDEST).min(W) - x, (b[3] + WIDEST).min(W) - y);
            let (to, from) = (|a: usize| (a / W - y) * w + a % W - x, |k: usize| (y + k / w) * W + x + k % w);
            let z: Vec<i32> = (0..w * h).map(|k| self.code[from(k)] as i32).collect();
            // From both sides at once, as far as the water runs on without a step.
            const ABOVE: u8 = 1;
            const BELOW: u8 = 2;
            let mut side = vec![0; w * h];
            for p in &line { side[to(p[1])] = BELOW }
            for p in &line { side[to(p[0])] = ABOVE }
            let mut front: Vec<usize> = line.iter().flatten().map(|&a| to(a)).collect();
            for _ in 0..WIDEST {
                let mut next: Vec<usize> = front.iter().flat_map(|&k| grid::sides(k, w, h)).filter(|&k| side[k] == 0 && river.has(from(k))).collect();
                next.sort_unstable();
                next.dedup();
                let reach = |k: usize, s: u8| grid::sides(k, w, h).filter(|&q| side[q] == s).map(|q| z[q]).max();
                let of = |k: usize| [ABOVE, BELOW].into_iter().find(|&s| reach(k, s).is_some_and(|r| (r - z[k]).abs() <= least));
                let more: Vec<(usize, u8)> = next.into_iter().filter_map(|k| Some((k, of(k)?))).collect();
                if more.is_empty() { break }
                for &(k, s) in &more { side[k] = s }
                front = more.into_iter().map(|m| m.0).collect();
            }
            // What has lower water within four samples to both sides lies in the midst of a river.
            let (away, near) = grid::nearest(|k| side[k] == BELOW, w, h);
            let open = if real { Vec::new() } else { grid::nearest(|k| away[k] > 16, w, h).0 };
            let mut above: Vec<usize> = (0..w * h).filter(|&k| side[k] == ABOVE).collect();
            above.retain(|&k| {
                let midst = !real && open[k] > 16;
                if midst { self.code[from(k)] = z[near[k] as usize] as u16 }
                !midst
            });
            // A canal or pond beside the river keeps near to it. Behind a step across a river its water goes on and on.
            let far = grid::percentile(&mut above.iter().map(|&k| (away[k] as f32).sqrt()).collect::<Vec<_>>(), 90.0);
            if far < (line.len() as f32 / 12.0).max(POND) { for k in above { self.river.unset(from(k)) } }
        }
    }

    /// Makes rapids of the steps in rivers where the radar did not see water at both heights within a few samples, unless one of the true `falls` is near: a dam stood
    /// there that is gone, or a glacier where water is now. Gives the banks that lakes beside them get.
    fn eased(&mut self, first: &dyn Fn(usize) -> i32, falls: &[[f64; 2]]) -> Bits {
        let (river, mut sunk, mut bank) = (self.river.clone(), Bits::new(W, W), Bits::new(W, W));
        let mut lines = self.lines(&river, STEEP);
        lines.sort_by_cached_key(|l| (2.0 * middle(l.iter().map(|p| self.code[p[1]]))) as u32);
        for line in lines {
            let seen = |a: usize| {
                let (own, part) = (self.code[a] as i32, |v: usize| v.saturating_sub(4)..(v + 5).min(W));
                part(a / W).any(|j| part(a % W).any(|i| (first(j * W + i) - own).abs() <= 2 * UNIT))
            };
            let deep = line.iter().any(|p| (self.code[p[1]] as i32) < ZERO as i32 - 2 * UNIT);
            if deep || rapids(&line) || beside(falls, &line) || 2 * line.iter().filter(|p| seen(p[0]) && seen(p[1])).count() > line.len() { continue }
            let mut under = BTreeMap::<usize, i32>::new();
            for [top, foot] in line { let u = under.entry(top).or_default(); *u = (*u).max(self.code[foot] as i32) }
            self.ramp(&river, under, &mut sunk);
        }
        if !sunk.any() { return bank }
        for [a, b] in self.touching(&self.wet(), 2 * UNIT) { if self.lake.has(a) && sunk.has(b) { bank.set(a) } }
        for a in bank.each() { self.lake.unset(a) }
        bank
    }
    /// Lets the water above a step come down to that `under` it by `EASY` a sample, and rise as it did apart from that. Marks which water that is.
    fn ramp(&mut self, river: &Bits, under: BTreeMap<usize, i32>, sunk: &mut Bits) {
        let z = |w: &Waters, a: usize| w.code[a] as i32;
        let (mut seen, mut k) = (Bits::new(W, W), 0);
        let mut todo: Vec<(usize, i32, i32, i32)> = under.into_iter().map(|(top, low)| (top, low, z(self, top) - low, 0)).collect();
        for t in &todo { seen.set(t.0) }
        while k < todo.len() {
            let (a, low, fall, far) = todo[k];
            k += 1;
            if fall <= EASY * (far + 1) { continue }
            for b in around(a) {
                if !seen.has(b) && river.has(b) && (z(self, a) - z(self, b)).abs() <= STEEP { seen.set(b); todo.push((b, low, fall, far + 1)) }
            }
        }
        for (a, low, fall, far) in todo { self.code[a] = z(self, a).min((z(self, a) - fall).max(low) + EASY * far) as u16; sunk.set(a) }
    }

    /// Lifts the hollows between broad water and higher ground up to that water. What leads farther away, or to lower water or ground, is a valley and stays. Gives which
    /// samples rose, and the water to which each did.
    fn raised(&mut self) -> Vec<Pair> {
        // Broad is what holds a disc five samples wide, its corners cut.
        let disc = |m: &Bits| Bits::mix([&m.grown_by(2, 1), &m.grown_by(1, 2)], |[a, b]| a | b);
        let not = |m: &Bits| Bits::mix([m], |[v]| !v);
        let broad = disc(&not(&disc(&not(&self.wet()))));
        if !broad.any() { return Vec::new() }
        // The highest such water in and beside each cell of eight samples: most ground stands over that.
        const C: usize = W / 8;
        let mut high = vec![0u16; C * C];
        for a in Bits::mix([&broad, &not(&broad).grown(1)], |[b, n]| b & n).each() { let h = &mut high[a / W / 8 * C + a % W / 8]; *h = self.code[a].max(*h) }
        let widen = |a: &mut [u16], by: usize| {
            let old = a.to_vec();
            for (a, b) in a[by..].iter_mut().zip(&old) { *a = (*a).max(*b) }
            for (a, b) in a.iter_mut().zip(&old[by..]) { *a = (*a).max(*b) }
        };
        for row in high.chunks_exact_mut(C) { widen(row, 1) }
        widen(&mut high, C);
        thread_local!(static HELD: Zeros<u16> = const { Zeros::new(Vec::new()) });
        let (mut low, mut far, mut held) = (Bits::new(W, W), Bits::new(W, W), zeros(&HELD, W * W));
        let mut under = self.land(&broad.grown(NEAR));
        for (k, some) in under.a.iter_mut().enumerate().filter(|(_, some)| **some != 0) {
            let high: [u16; 64] = from_fn(|i| high[k / (W / 64) / 8 * C + k % (W / 64) * 8 + i / 8]);
            *some &= grid::each64(&self.code[64 * k..], &high, |c, h| c < h);
        }
        for a in under.each() {
            let Some((d, water)) = broad.near(a) else { continue };
            if d >= (NEAR + 1) * (NEAR + 1) || self.code[a] >= self.code[water] { continue }
            low.set(a);
            held[a] = self.code[water];
            if d >= NEAR * NEAR { far.set(a) }
        }
        let mut out = Vec::new();
        for p in low.parts(true) {
            let b = extent(p.iter().map(|&a| a as usize));
            let leads = |a: usize| far.has(a) || around(a).into_iter().any(|b| (if low.has(b) { held[b] } else { self.code[b] }) + 2 * (UNIT as u16) < held[a]);
            if (b[2] - b[0]).max(b[3] - b[1]) >= LONG || p.iter().any(|&a| leads(a as usize)) { continue }
            out.extend(p.iter().map(|&a| [a as usize, broad.near(a as usize).unwrap().1]));
        }
        for &[a, _] in &out { self.code[a] = held[a] + 2 }
        for a in low.each() { held[a] = 0 }
        HELD.set(held);
        out
    }

    /// By how much lakes must sink, part by part: those that stand over most of their banks below four in five of them. Those that rivers run through stay, and long ones,
    /// over which the radar saw no trees.
    fn settled(&mut self) -> (Runs, Vec<f32>) {
        let (lakes, mut whole) = self.evened();
        let part = |a: usize| lakes.at(a % W, a / W) as usize;
        for a in Bits::mix([&self.lake, &self.river.grown(1)], |[l, r]| l & r).each() { whole[part(a)] = false }
        // For each sample of land beside lakes by how much the highest stands over it.
        let mut over = vec![Vec::new(); lakes.count + 1];
        for a in self.land(&self.lake.grown(1)).each() {
            let lakes = around(a).into_iter().filter(|&b| self.lake.has(b));
            let (top, at) = lakes.fold((0, a), |top, b| if self.code[b] > top.0 { (self.code[b], b) } else { top });
            let own = part(at);
            if whole[own] { over[own].push(top as i32 - self.code[a] as i32) }
        }
        let fall = |o: &mut Vec<i32>| { o.sort_unstable(); if o.is_empty() || o[o.len() / 2] <= 0 { 0.0 } else { o[4 * o.len() / 5] as f32 } };
        (lakes, over.iter_mut().map(fall).collect())
    }

    /// By how much rivers must sink around each block, in codes: below four in five of their banks where they stand over most of them, but not at lakes.
    fn excess(&self) -> Vec<f32> {
        let mut out = vec![0f32; ROW * W / BLOCK];
        let block = |a: usize| a / W / BLOCK * ROW + a % W / BLOCK;
        let (mut some, mut ask, mut lakes) = (Bits::new(ROW, W / BLOCK), Bits::new(ROW, W / BLOCK), Bits::new(ROW, W / BLOCK));
        // How much land lies beside rivers, then the sum and the squares of how high the river stands over it, in codes, between 8 m under and 40 m over.
        let mut all = vec![[0f32; 3]; out.len()];
        for a in Bits::mix([&self.river.grown(1), &self.river, &self.sea], |[b, r, s]| b & !r & !s).each() {
            if self.lake.has(a) { lakes.set(block(a)); continue }
            let top = around(a).into_iter().filter(|&b| self.river.has(b)).map(|b| self.code[b]).max().unwrap();
            let (over, b) = ((top as i32 - self.code[a] as i32).clamp(-32, 160) as f32, &mut all[block(a)]);
            *b = [b[0] + 1.0, b[1] + over, b[2] + over * over];
            some.set(block(a));
        }
        for a in self.river.each() { ask.set(block(a)) }
        tents(&some, &ask.grown(1), 4, |k| from_fn(|q| from_fn(|i| all[64 * k + i][q])), |k, [count, total, squares]| {
            let mean = total / count.max(1.0);
            let spread = (squares / count.max(1.0) - mean * mean).max(0.0).sqrt();
            let over = (mean + 0.84 * spread).max(0.0) * (mean / spread.max(1.0) + 1.0).clamp(0.0, 1.0) * (count / (count + 81.0));
            let far = lakes.near(k).map_or(1.0, |(d, _)| ((d as f32).sqrt() / 8.0).min(1.0));
            out[k] = over * far * far * (3.0 - 2.0 * far);
        });
        out
    }
}
/// What blocks tell, between their middles.
fn between(blocks: &[f32], a: usize) -> f32 {
    let [x, y] = [a % W, a / W].map(|v| ((v as f32 + 0.5) / BLOCK as f32 - 0.5).max(0.0));
    let (i, j) = ((x as usize).min(W / BLOCK - 2), (y as usize).min(W / BLOCK - 2));
    let (u, v, k) = (x - i as f32, y - j as f32, j * ROW + i);
    (1.0 - v) * ((1.0 - u) * blocks[k] + u * blocks[k + 1]) + v * ((1.0 - u) * blocks[k + ROW] + u * blocks[k + ROW + 1])
}
