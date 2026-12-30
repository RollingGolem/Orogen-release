//! Lays flats of mud and salt in place of lakes in which satellites seldom see water: the radar came when they were wet, or a map drew them.
//! `run` gives the squares of `BLOCK` samples whose middle lies on a flat of the patches that were due, by row and column: `plains` salts them.
use super::{edits::Edit, grid::Runs, ground::*, lakes::Book};
use crate::catalog::par;
use std::{cell::LazyCell, collections::{BTreeMap, HashMap, HashSet}};

/// Samples between the places at which lakes are looked at, and to a side of the squares of which `run` tells.
const STEP: usize = 8;
pub const BLOCK: usize = 32;
/// Farther from the equator ice hides lakes for much of the year. Where ice sheets lay clouds and shade do, and no lake there is a flat.
const NORTH: f64 = 55.0;
/// Samples about a place in a lake that people drained or starve in which none is a flat, for it counts as this much wetter.
const ABOUT: i32 = 100;
const WET: i64 = 1 << 40;

/// The lakes of a patch: at how many places more each is seldom wet than not, and which touch its sides in the south, north, west and east, by runs along these.
struct Told { more: Vec<i64>, sides: [Vec<[u32; 3]>; 4] }

fn asked(e: &Earth, book: &Book, spared: &[[f64; 2]], key: usize) -> Told {
    let ((x, y), n) = (place(key), N as i32);
    let Some(p) = e.patch(x, y) else { return Told { more: vec![0], sides: Default::default() } };
    let ([x, y], lakes) = ([x * n, y * n], Runs::new(p.all(), LAKE, N, true));
    let (mut more, wet) = (vec![0; lakes.count + 1], LazyCell::new(|| e.wet(x, y, x + n, y + n)));
    let lake = |at: At| p.kind((at[1].clamp(0, n - 1) * n + at[0].clamp(0, n - 1)) as usize) == LAKE;
    for j in (0..N).step_by(STEP) { for r in lakes.row(j) { for i in (r[0] as usize..r[1] as usize).filter(|i| i % STEP == 0) {
        if !about([i as i32, j as i32], 1).all(lake) { continue }
        let at = e.globe((x + i as i32) as f64, (y + j as i32) as f64);
        more[r[2] as usize] += if at[0].abs() < NORTH && !book.ice(at) && wet[j * N + i] == 0 { 1 } else { -1 };
    } } }
    for [i, j] in spared.iter().map(|at| [at[0] as i32 - x, at[1] as i32 - y]) {
        let rows = (j - ABOUT).max(0)..(j + ABOUT + 1).min(n);
        for r in rows.flat_map(|j| lakes.row(j as usize)) { if r[0] as i32 <= i + ABOUT && r[1] as i32 > i - ABOUT { more[r[2] as usize] = -WET } }
    }
    let column = |i: usize| (0..N).map(|j| (j as u32, lakes.at(i, j))).filter(|c| c.1 > 0).map(|(j, l)| [j, j + 1, l]).collect();
    Told { sides: [lakes.row(0).to_vec(), lakes.row(N - 1).to_vec(), column(0), column(N - 1)], more }
}
/// The lakes of some patches in one list: where those of each patch begin, under which of them each counts, for what crosses from patch to patch is one, and what these
/// sum up to.
fn joined(told: &BTreeMap<usize, Told>) -> (HashMap<usize, usize>, Vec<usize>, Vec<i64>) {
    fn top(of: &mut [usize], mut k: usize) -> usize { while of[k] != k { of[k] = of[of[k]]; k = of[k] } k }
    // The runs along each row and column of the lattice on which patches begin or end, in their order.
    let (mut begin, mut more, mut lines) = (HashMap::new(), Vec::new(), HashMap::<(usize, usize), Vec<[usize; 3]>>::new());
    for (&key, t) in told {
        let (x, y) = (key % GRID * N, key / GRID * N);
        for (side, (way, line, from)) in t.sides.iter().zip([(0, y, x), (0, y + N - 1, x), (1, x, y), (1, x + N - 1, y)]) {
            lines.entry((way, line)).or_default().extend(side.iter().map(|r| [from + r[0] as usize, from + r[1] as usize, more.len() + r[2] as usize]));
        }
        begin.insert(key, more.len());
        more.extend(&t.more);
    }
    let mut of: Vec<usize> = (0..more.len()).collect();
    for (&(way, line), a) in lines.iter().filter(|l| l.0.1 % N == N - 1) {
        let (b, mut k) = (lines.get(&(way, line + 1)).map_or(&[][..], |b| b), 0);
        for r in a {
            while k < b.len() && b[k][1] < r[0] { k += 1 }
            for s in b[k..].iter().take_while(|s| s[0] <= r[1]) { let (p, q) = (top(&mut of, r[2]), top(&mut of, s[2])); of[p.max(q)] = p.min(q) }
        }
    }
    for k in 0..of.len() { of[k] = top(&mut of, k); if of[k] != k { more[of[k]] += more[k] } }
    (begin, of, more)
}

/// Dries lakes of a patch. Where a map drew them the ground is as satellites saw it.
fn fallen(e: &Earth, key: usize, dry: &[bool]) -> ((usize, Change), Vec<[u16; 2]>) {
    let (x, y) = place(key);
    let (p, first, mut told, mut pans) = (e.patch(x, y).unwrap(), e.first(x, y), Change::default(), Vec::new());
    let lakes = Runs::new(p.all(), LAKE, N, true);
    for j in 0..N { for r in lakes.row(j).iter().filter(|r| dry[r[2] as usize]) { for i in r[0] as usize..r[1] as usize {
        let a = j * N + i;
        told.add(a, first.as_ref().filter(|f| f.kind(a) == LAND).map_or_else(|| p.code(a) - 2, |f| f.code(a)), LAND);
        if i % BLOCK == BLOCK / 2 && j % BLOCK == BLOCK / 2 { pans.push([y as usize * N + j, x as usize * N + i].map(|v| (v / BLOCK) as u16)) }
    } } }
    (e.change(key, &[told]), pans)
}

pub fn run(e: &mut Earth, book: &Book, edits: &[Edit], due: &[usize]) -> Vec<[u16; 2]> {
    let spared: Vec<[f64; 2]> = edits.iter().filter(|l| l.verb == "starved" || l.verb == "fill").map(|l| e.cell(l.number(0), l.number(1))).collect();
    let there: HashSet<usize> = e.keys().into_iter().collect();
    // Only where one may be, and wherever the lakes of there go on.
    let corner = |k: usize, q: At| e.globe((k % GRID * N) as f64 + q[0] as f64 * N as f64 / 8.0, (k / GRID * N) as f64 + q[1] as f64 * N as f64 / 8.0);
    let ours: Vec<usize> = due.iter().copied().filter(|&k| about([4, 4], 4).any(|q| { let at = corner(k, q); at[0].abs() < NORTH + 0.2 && !book.ice(at) })).collect();
    let (mut told, mut ask) = (BTreeMap::new(), ours.clone());
    let (begin, of, more) = loop {
        told.extend(par::map(ask.len(), |k| (ask[k], asked(e, book, &spared, ask[k]))));
        let (begin, of, more) = joined(&told);
        let mut near = vec![false; of.len()];
        for k in &ours { for l in 1..told[k].more.len() { near[of[begin[k] + l]] = true } }
        let sides = told.iter().flat_map(|(&k, t)| t.sides.iter().zip([k.wrapping_sub(GRID), k + GRID, k.wrapping_sub(1), k + 1]).map(move |(s, next)| (k, s, next)));
        let on: HashSet<usize> = sides.filter(|(k, side, next)| {
            there.contains(next) && !told.contains_key(next) && side.iter().any(|r| near[of[begin[k] + r[2] as usize]])
        }).map(|s| s.2).collect();
        if on.is_empty() { break (begin, of, more) }
        ask = on.into_iter().collect();
    };
    let dry = |k: usize| (0..told[&k].more.len()).map(|l| more[of[begin[&k] + l]] > 0).collect::<Vec<bool>>();
    let some: Vec<(usize, Vec<bool>)> = ours.iter().map(|&k| (k, dry(k))).filter(|s| s.1.contains(&true)).collect();
    let (changes, pans): (Vec<_>, Vec<_>) = par::map(some.len(), |k| fallen(e, some[k].0, &some[k].1)).into_iter().unzip();
    e.lay(changes);
    pans.concat()
}
