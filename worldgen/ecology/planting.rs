//! Competing stems, shade from older cohorts and the banks of streams.
use super::habitat::{self, Grounds, Habitat, Shadeward, Spots};
use super::{palette::{self, Choices, Pick}, *};
use crate::catalog::layout::{HALO, PITCH_STEP};
use crate::catalog::math::m32::hypot;
use crate::catalog::species::{Form, Profile, PROFILES, REDWOOD, RIVER_COBBLES, SEA_STACK, STACK_HEIGHTS, TALUS, VARIANTS};
use crate::catalog::{biome, joints, records::Plant, rng, rock};
use crate::worldgen::tile::{bilinear, climb, height_of, species_of, water_at, Crown, Id, Planted, ASPECTS, DRY};
use crate::worldgen::{amplify::detail, map, map::patch::Patch, noise, spatial::{Grid, Points}};
use std::array::from_fn;
use std::f32::consts::{FRAC_PI_2, TAU};

/// Radians between successive stones around a deposit, so that no two line up.
const GOLDEN_ANGLE: f32 = 2.399_963;
const BEARING: f32 = TAU / ASPECTS as f32;

/// The shade of a stone, through which nothing grows, and the radius of its foot per metre of height.
const STONE: f32 = -1.0;
const FOOT: f32 = 0.6;

fn profile(p: Plant) -> &'static Profile { &PROFILES[species_of(p) as usize] }

/// Whether a plant is a stone that lies on the ground.
fn footed(p: Plant) -> bool { let form = profile(p).form; form == Form::Boulder || form.loose() }

/// Crowns over a child tile and stones on it: its parent's, and those the parent inherited.
pub fn shade(parent: &Tile, child: Id) -> Vec<Crown> {
    let (side, margin) = (parent.id.side() as f32 * 0.5, (HALO as f64 * child.cell()) as f32);
    let own = placed_at(parent.id.level).into_iter().flat_map(|class| parent.plants.iter().filter_map(move |&p| {
        let form = profile(p).form;
        if matches!(form, Form::FallenLog | Form::Cliff | Form::Stack) { return None }
        let (reach, shade) = if footed(p) { (FOOT, STONE) } else { (class.crown, if form == Form::Snag { 0.0 } else { class.shade }) };
        Some(Crown { x: p.x, y: p.y, radius: height_of(p) * reach, shade })
    }));
    parent.shade.iter().copied().chain(own).filter_map(|crown| {
        let (x, y) = (crown.x - (child.x & 1) as f32 * side, crown.y - (child.y & 1) as f32 * side);
        let reach = crown.radius.max(detail::drift_reach(crown.radius)) + margin;
        (x.min(y) > -reach && x.max(y) < side + reach).then_some(Crown { x, y, ..crown })
    }).collect()
}

#[inline(always)]
fn fraction(bits: u64, shift: u32) -> f32 { (bits >> shift & 0xFFFF) as f32 / 65536.0 }

/// Whether the stem of one of the three adjacent cells that can hold such a one is closer than `spacing` and ranks higher. Only the seeds are needed,
/// including across tile edges.
fn crowded(salt: u64, x: i64, y: i64, seed: u64, spacing: f32) -> bool {
    let near = [0, 16].map(|shift| { let t = fraction(seed, shift); if t > 1.0 - spacing { 1 } else if t < spacing { -1 } else { 0 } });
    let loses = |dx: i64, dy: i64| {
        let other = noise::hash(salt, x + dx, y + dy);
        let a = dx as f32 + fraction(other, 0) - fraction(seed, 0);
        let b = dy as f32 + fraction(other, 16) - fraction(seed, 16);
        other.rotate_left(16) < seed.rotate_left(16) && a * a + b * b < spacing * spacing
    };
    let [dx, dy] = near;
    dx != 0 && loses(dx, 0) || dy != 0 && loses(0, dy) || dx != 0 && dy != 0 && loses(dx, dy)
}

fn direction(angle: f32) -> [f32; 2] { [noise::cosine(angle / TAU), noise::cosine(angle / TAU - 0.25)] }

// Compare slopes at the half steps of the packed bearing and pitch.
const fn tangent(angle: f32) -> f32 { noise::sine(angle) / noise::sine(FRAC_PI_2 - angle) }
const NEAR: f32 = tangent(TAU / 32.0);
const FAR: f32 = tangent(3.0 * TAU / 32.0);
const LOW: f32 = tangent(0.5 * PITCH_STEP);
const MID: f32 = tangent(1.5 * PITCH_STEP);
const HIGH: f32 = tangent(2.5 * PITCH_STEP);

fn aspect(dx: f32, dy: f32) -> u8 {
    let (a, b) = (dx.abs().max(dy.abs()), dx.abs().min(dy.abs()));
    let mut turn = (b > a * NEAR) as u8 + (b > a * FAR) as u8;
    if dy.abs() > dx.abs() { turn = 4 - turn }
    if dx < 0.0 { turn = 8 - turn }
    if dy < 0.0 { 16 - turn & 15 } else { turn }
}

fn pitch(grade: f32, cliff: bool) -> u8 {
    // The scanned faces stand upright on a grade of one in 0.78.
    let (value, steps) = if cliff { ((0.78 * grade - 1.0) / (0.78 + grade), [-MID, -LOW, LOW]) } else { (grade, [LOW, MID, HIGH]) };
    steps.into_iter().filter(|&step| value >= step).count() as u8
}

/// Sea stacks that were surveyed, in the order of their models: latitude and longitude.
const STACKS: [[f64; 2]; 3] = [[62.07540, -7.41440], [62.07582, -7.41488], [62.07174, -7.41123]];
/// Metres between the places where a cliff may have left a stack, and the samples to every side among which the cliff stands.
const STACK_CELL: f64 = 256.0;
const STACK_REACH: usize = 4;
const STACK_SEED: u64 = 0x5354_4143;

/// The step of the compass tells one stack from another.
fn stack(x: f64, y: f64, height: f32, kind: u8, which: usize) -> Plant {
    Planted { x: x as f32, y: y as f32, z: 0.0, height, species: SEA_STACK, tint: kind, aspect: which as u8, pitch: 0 }.pack()
}

/// A stopped fragment must clear the others from the same fall, at most nine.
fn crowded_chips(others: &[Plant], x: f32, y: f32, size: f32) -> bool {
    others.iter().any(|&p| {
        let (gap, dx, dy) = (0.8 * (size + height_of(p)), x - p.x, y - p.y);
        dx * dx + dy * dy < gap * gap
    })
}

/// Takes away the plants that stones of their own size class lie on.
fn uproot(id: Id, bins: usize, plants: &mut Vec<Plant>) {
    let stones: Vec<Plant> = plants.iter().copied().filter(|&p| footed(p)).collect();
    if stones.is_empty() { return }
    let boxes: Vec<_> = stones.iter().map(|&p| disc(p.x, p.y, FOOT * height_of(p))).collect();
    let near = spatial::grid([0.0; 2], id.side() / bins as f64, bins, &boxes);
    plants.retain(|&p| profile(p).rock || !near.at(p.x as f64, p.y as f64).iter().any(|&k| {
        let stone = stones[k as usize];
        hypot(stone.x - p.x, stone.y - p.y) < FOOT * height_of(stone)
    }));
}

fn disc(x: f32, y: f32, radius: f32) -> Bounds { let at = [x as f64, y as f64]; spatial::around(at, at, radius as f64) }

/// A candidate plant and what surrounds it, before its habitat is known.
struct Seed {
    /// Its place in the world's planting lattice.
    gx: i64,
    gy: i64,
    bits: u64,
    /// Cells from the tile's corner.
    u: f32,
    v: f32,
    elevation: f32,
    level: f32,
    /// Grade of the whitewater that it stands in.
    rapid: f32,
    /// Light that older trees take, and whether it lies under a trunk or a stone.
    shade: f32,
    trunk: bool,
    moisture: f32,
    beside: bool,
    river_rock: bool,
}

/// Ground, water and shade over a tile, which every candidate plant reads.
struct Bed<'a> {
    t: &'a Tile,
    origin: [f64; 2],
    cell: f32,
    class: &'a Class,
    snow: &'a [i32],
    shade: Grid,
    banks: &'a [Bank],
    streams: Grid,
    shadeward: Shadeward,
}

impl Bed<'_> {
    /// Elevation and rises on the triangle that terrainMesh draws here.
    #[inline]
    fn face(&self, x: f32, y: f32) -> (f32, f32, f32) {
        let (u, v) = (x / self.cell, y / self.cell);
        let i = (v as usize + HALO) * S + u as usize + HALO;
        let ([a, b], [c, d]) = ([0, 1].map(|k| self.t.height[i + k]), [0, 1].map(|k| self.t.height[i + S + k]));
        let (across, up) = (u.fract(), v.fract());
        let (dx, dy) = if across > up { (b - a, d - b) } else { (d - c, c - a) };
        ((a as f32 + across * dx as f32 + up * dy as f32) * 1e-3, dx as f32, dy as f32)
    }

    fn rest(&self, x: f32, y: f32, height: f32, kind: u8, tint: u8) -> Plant {
        let (z, dx, dy) = self.face(x, y);
        let grade = (dx * dx + dy * dy).sqrt() * (1e-3 / self.cell);
        Planted { x, y, z: z - PROFILES[kind as usize].burial * height, height, species: kind, tint, aspect: aspect(dx, dy), pitch: pitch(grade, false) }.pack()
    }

    fn sheds(&self, p: Plant) -> bool {
        let (form, buried) = (profile(p).form, || !self.snow.is_empty() && bilinear(self.snow, (p.x / self.cell) as f64, (p.y / self.cell) as f64) > 0.4);
        // Chips lie round a great boulder, unless snow has buried them.
        form.loose() || form == Form::Boulder && height_of(p) > 0.9 && !buried()
    }

    /// A fragment would travel `radius` on the flat. A rise spends its remaining head, a drop adds to it.
    fn runout(&self, p: Plant, way: [f32; 2], radius: f32, start: f32, side: f32) -> f32 {
        let (step, friction) = (0.5 * radius, 0.44);
        let mut head = friction * radius;
        for i in 1..=4 {
            let r = i as f32 * step;
            let (x, y) = (p.x + way[0] * r, p.y + way[1] * r);
            if x.min(y) < 0.0 || x.max(y) >= side { return r }
            let next = friction * (radius - r) + (start - self.face(x, y).0);
            if next <= 0.0 { return r - step + step * (head / (head - next)) }
            head = next;
        }
        2.0 * radius
    }

    fn scatter_stones(&self, plants: &mut Vec<Plant>) {
        let parents: Vec<Plant> = plants.iter().copied().filter(|&p| self.sheds(p)).collect();
        // Divide the spare slab slots uniformly across the original deposits.
        let Some(limit) = (MAX_PLANTS - plants.len()).checked_div(parents.len()) else { return };
        let side = N as f32 * self.cell;
        for &p in &parents {
            let (kind, height, tint, form) = (species_of(p), height_of(p), tile::tint_of(p), profile(p).form);
            let seed = noise::hash(SCATTER, p.x.to_bits() as i64, p.y.to_bits() as i64);
            let boulder = form == Form::Boulder;
            let chip = if !boulder { kind } else if tint >> rock::KIND_BITS == rock::ZONE[biome::DESERT as usize] { RIVER_COBBLES } else { TALUS };
            let talus = boulder || form == Form::Talus;
            let (n, falloff) = if talus { (5 + seed % 6, 0.34) } else { (3 + seed % 4, 0.15) };
            let phase = TAU * fraction(seed, 32);
            let rolling = talus && tile::pitch_of(p) > 0;
            let start = if rolling { self.face(p.x, p.y).0 } else { 0.0 };
            let first = plants.len();
            for j in 0..n.min(limit as u64) {
                let bits = rng::mix(seed.wrapping_add(j));
                let way = direction(phase + GOLDEN_ANGLE * j as f32 + fraction(bits, 0) * 0.67);
                let mut radius = (1.82 + 1.35 * fraction(bits, 16) + 0.19 * j as f32) * height * if boulder { 0.55 } else { 1.0 };
                if rolling { radius = self.runout(p, way, radius, start, side) }
                let (x, y) = (p.x + way[0] * radius, p.y + way[1] * radius);
                if x.min(y) < 0.0 || x.max(y) >= side { continue }
                // Many small chips lie round a boulder for each large one.
                let roll = fraction(bits, 48);
                let tall = if boulder { 0.36 * (0.3 + 1.6 * (roll * (roll * roll))) } else { (0.45 + 0.34 * roll) / (1.0 + falloff * j as f32) } * height;
                if rolling && (radius < 0.8 * (height + tall) || crowded_chips(&plants[first..], x, y, tall)) { continue }
                let stone = self.rest(x, y, tall, chip, tint);
                if rolling && stone.z + tall + WADE < water_at(&self.t.water, (x / self.cell) as f64, (y / self.cell) as f64) { continue }
                plants.push(stone);
            }
        }
    }

    /// How surely a gully in a wall bare of snow opens some way uphill of a seed at `x`, `y`, and has shed its blocks onto a cone here.
    fn below_crag(&self, s: &Seed, x: f64, y: f64) -> f32 {
        let up = climb(&self.t.height, s.u, s.v, 2.0);
        let rise = hypot(up[0], up[1]);
        if rise <= 0.0 { return 0.0 }
        let shed = |reach: f32| {
            let [i, j] = [s.u + up[0] * reach / (rise * self.cell), s.v + up[1] * reach / (rise * self.cell)].map(|at| at.clamp(-3.0, N as f32 + 2.0) as f64);
            let wall = bilinear(&self.t.height, i, j);
            let bare = noise::ramp((wall - s.elevation) / reach, 0.7, 1.2) * noise::ramp(bilinear(self.snow, i, j), 0.6, 0.3);
            if bare <= 0.0 { return 0.0 }
            let (dx, dy) = (up[0] / rise, up[1] / rise);
            let at = [x + (dx * reach) as f64, y + (dy * reach) as f64, wall as f64];
            bare * joints::gully(&joints::panel(joints::stray(at, false).at), [-dx, -dy, 0.0])
        };
        shed(6.0).max(shed(14.0))
    }

    /// The candidate in one cell of the planting lattice, where one can live.
    fn sow(&self, col: usize, row: usize) -> Option<Seed> {
        let (class, cell, t) = (self.class, self.cell, self.t);
        let (gx, gy) = ((t.id.x as usize * SIDE + col) as i64, (t.id.y as usize * SIDE + row) as i64);
        let bits = noise::hash(LATTICE + class.salt, gx, gy);
        if fraction(bits, 32) >= class.density { return None }

        let u = (col as f32 + fraction(bits, 0)) * PLANT_STEP as f32;
        let v = (row as f32 + fraction(bits, 16)) * PLANT_STEP as f32;
        let (px, py) = (u * cell, v * cell);
        let (elevation, level) = (bilinear(&t.height, u as f64, v as f64), water_at(&t.water, u as f64, v as f64));
        if level == 0.0 && elevation <= 0.0 { return None }
        let mut rapid = 0.0;
        if elevation - level < -WADE {
            if class.size != Size::Midstory || level - elevation > 7.5 || self.banks.is_empty() { return None }
            let fall = climb(&t.water, u, v, 2.0);
            rapid = hypot(fall[0], fall[1]) / (4.0 * cell);
            if rapid <= 0.02 || rapid >= 3.0 { return None }
        }
        // Integer accumulation is independent of the streamer's Morton order.
        let (mut depth, mut trunk) = (0, false);
        let stem = if class.level <= CANOPY.level { 0.085 } else { 0.012 };
        for &index in self.shade.at(px as f64, py as f64) {
            let crown = &t.shade[index as usize];
            let d2 = (crown.x - px) * (crown.x - px) + (crown.y - py) * (crown.y - py);
            let r2 = crown.radius * crown.radius;
            if d2 < r2 {
                trunk |= crown.shade == STONE || d2 < r2 * stem;
                depth += (255.0 * crown.shade.max(0.0) * noise::ramp(d2 / r2, 1.0, 0.34)) as u32;
            }
        }
        let (mut moisture, mut beside, mut river_rock) = (0.0f32, false, false);
        let (x, y) = (self.origin[0] + px as f64, self.origin[1] + py as f64);
        for &index in self.streams.at(x, y) {
            let bank = &self.banks[index as usize];
            let distance = bank.segment.project(x, y).squared.sqrt() as f32;
            if !bank.segment.is_point() { moisture = moisture.max(bank.moisture(W::all(distance)).first()) }
            beside |= distance < bank.width * 0.5 + class.clearance;
            river_rock |= distance < bank.width * 0.6 + class.clearance;
        }
        Some(Seed { gx, gy, bits, u, v, elevation, level, rapid, shade: depth as f32 / (100.0 + depth as f32), trunk, moisture, beside, river_rock })
    }

    /// Grows up to eight seeds.
    fn raise(&self, seeds: &[Seed], patch: &mut Patch, choices: &mut Choices, plants: &mut Vec<Plant>) {
        let (t, class) = (self.t, self.class);
        // Lanes past the last seed repeat it.
        let seed = |k: usize| &seeds[k.min(seeds.len() - 1)];
        let lanes = |f: fn(&Seed) -> f32| W::each(|k| f(seed(k)));
        let (u, v, elevation) = (lanes(|s| s.u), lanes(|s| s.v), lanes(|s| s.elevation));
        let [x, y] = [u, v].map(|at| (at * self.cell).array());
        let at = Points { x: x.map(|x| self.origin[0] + x as f64), y: y.map(|y| self.origin[1] + y as f64) };
        let near: [usize; 8] = from_fn(|k| ((v.lane(k) + 0.5) as usize + HALO) * S + (u.lane(k) + 0.5) as usize + HALO);
        let bytes = |raster: &[u8]| if raster.is_empty() { W::ZERO } else { W::each(|k| raster[near[k]] as f32) };
        let snow = if self.snow.is_empty() { W::ZERO } else { W::each(|k| bilinear(self.snow, u.lane(k) as f64, v.lane(k) as f64)) };
        let craggy = !self.snow.is_empty() && class.size == Size::Midstory;
        let crag = if craggy { W::each(|k| seeds.get(k).map_or(0.0, |s| self.below_crag(s, at.x[k], at.y[k]))) } else { W::ZERO };
        let h = Habitat::new(patch, Grounds {
            at, elevation, water: lanes(|s| s.level), banks: lanes(|s| s.moisture),
            form: habitat::landforms_at(&t.height, u, v, elevation, self.cell, &self.shadeward),
            spray: bytes(&t.salt), rocky: bytes(&t.rocky), snow: cover::settled(t.id).then_some(snow),
        });
        let woods = h.woods();
        let h = Spots::new(&woods, class, crag);
        let variation = from_fn(|k| noise::hash(VARIATION + class.salt, seed(k).gx, seed(k).gy));
        let rank = from_fn(|k| fraction(seed(k).bits, 32) / class.density);
        let mut found = palette::candidates(&h, class, lanes(|s| s.shade), choices, rank, variation);
        let rapid = lanes(|s| s.rapid);
        if rapid.gt(0.0).any() {
            let ribs = palette::rapid_outcrops(&h, rapid, rank);
            for k in 0..8 { if rapid.lane(k) > 0.0 { found[k] = ribs[k] } }
        }
        if found.iter().all(Option::is_none) { return }
        let maturity = if matches!(class.size, Size::Overstory | Size::Canopy) { 0.52 * (h.noise(palette::AGE) - 0.5) } else { W::ZERO };
        let spring = h.spring();
        plants.extend(seeds.iter().enumerate().filter_map(|(k, s)| self.grow(s, &h, k, found[k]?, variation[k], maturity.lane(k), spring)));
    }

    /// The plant that a seed grows into in a lane. `maturity` is how much older the trees around it are than most.
    fn grow(&self, s: &Seed, h: &Spots, k: usize, pick: Pick, variation: u64, maturity: f32, spring: W) -> Option<Plant> {
        let (class, cell, kind) = (self.class, self.cell, pick.species);
        let (x, y, clearance) = (s.u * cell, s.v * cell, h.clearance.lane(k));
        let Profile { rock, form, burial, waterworn, fills_walls, .. } = PROFILES[kind as usize];
        if rock {
            if class.level <= OVERSTORY.level && s.river_rock { return None }
        } else {
            let tree = class.level <= MIDSTORY.level;
            if s.trunk || s.beside && (tree || clearance > 0.32) { return None }
            if tree && class.size != Size::Giant && crowded(LATTICE + class.salt, s.gx, s.gy, s.bits, 0.30) { return None }
        }

        let cliff = form == Form::Cliff;
        let growth = if cliff { 1.0 } else { pick.viability };
        let mut age = fraction(s.bits, 48);
        if !rock { age = (age + maturity).clamp(0.0, 1.0) }
        let [low, high] = pick.height;
        let mut height = low + (high - low) * age;
        if rock {
            height *= 0.45 + 0.55 * growth;
        } else if kind == REDWOOD {
            height = low + (height - low) * growth;
        } else {
            height *= 0.87 + 0.13 * growth;
        }
        if fills_walls { let slope = h.slope.lane(k); height *= (1.0 + slope * slope).sqrt().sqrt().min(1.65) }
        if waterworn { height *= 0.46 + 0.54 * noise::ramp(clearance, 0.12, 1.8) }
        let roll = fraction(variation, 16);
        let tint = if rock { h.stone(k, h.patch.rock(k, fraction(rng::mix(s.bits), 16)), roll) } else { h.tint(k, roll, spring) };
        if form.loose() { return Some(self.rest(x, y, height, kind, tint)) }
        // Fit stone and windthrow to the grade across their footprint.
        let (log, boulder) = (form == Form::FallenLog, form == Form::Boulder);
        let (mut bearing, mut lean) = (0, 0);
        if cliff || boulder || log {
            let span = (if log { 2.4 } else { 0.4 } * height / cell).clamp(0.75, 2.5);
            let up = climb(&self.t.height, s.u, s.v, span);
            let rise = if log {
                bearing = variation as u8 & ASPECTS - 1;
                let way = direction(bearing as f32 * BEARING);
                let along = up[0] * way[0] + up[1] * way[1];
                if along < 0.0 { bearing ^= ASPECTS / 2 }
                along.abs()
            } else {
                bearing = aspect(up[0], up[1]);
                (up[0] * up[0] + up[1] * up[1]).sqrt()
            };
            let grade = rise / (2.0 * span * cell);
            // A face steeper than about forty degrees holds no loose block.
            if cliff && grade < 0.41 || boulder && grade > 0.85 { return None }
            lean = pitch(grade, cliff);
        }
        // Sand and snow have drifted up around whatever lies in them.
        let sunk = burial + if boulder { 0.2 * h.sandy().lane(k) + 0.3 * h.snow.lane(k) } else { 0.0 };
        Some(Planted { x, y, z: s.elevation - sunk * height, height, species: kind, tint, aspect: bearing, pitch: lean }.pack())
    }

    /// Plants the stacks of a coast: those that were surveyed, and groups off the cliffs of layered rock where nobody has looked closely.
    fn stacks(&self, world: &Map, plants: &mut Vec<Plant>) {
        let (t, side) = (self.t, self.t.id.side());
        for (k, s) in STACKS.iter().enumerate() {
            let p = world.sheet.place(s[0], s[1]);
            let (x, y) = (p[0] - self.origin[0], p[1] - self.origin[1]);
            if x.min(y) >= 0.0 && x.max(y) < side { plants.push(stack(x, y, STACK_HEIGHTS[k], rock::BASALT, k)) }
        }
        if !t.uncut.is_empty() { return }
        let across = (side / STACK_CELL) as usize;
        for k in 0..across * across {
            let (left, bottom) = ((k % across) as f64 * STACK_CELL, (k / across) as f64 * STACK_CELL);
            let (east, north) = (self.origin[0] + left, self.origin[1] + bottom);
            if noise::value(STACK_SEED, east / 3000.0, north / 3000.0) < 0.58 { continue }
            let seed = noise::hash(STACK_SEED, (east / STACK_CELL) as i64, (north / STACK_CELL) as i64);
            let spot = noise::unit2(seed);
            let (x, y) = (left + spot[0] as f64 * STACK_CELL, bottom + spot[1] as f64 * STACK_CELL);
            let middle = (y as f32 / self.cell) as usize * S + (x as f32 / self.cell) as usize + HALO * (S + 1);
            if t.height[middle] >= -1000 || t.water.get(middle).is_some_and(|&w| w != DRY) { continue }
            // The highest ground around, and the metres to the nearest.
            let (mut cliff, mut near) = (0, f32::MAX);
            for i in 0..(2 * STACK_REACH + 1) * (2 * STACK_REACH + 1) {
                let (dx, dy) = (i % (2 * STACK_REACH + 1), i / (2 * STACK_REACH + 1));
                let at = middle - STACK_REACH * (S + 1) + dy * S + dx;
                if t.height[at] <= 0 { continue }
                cliff = cliff.max(t.height[at]);
                near = near.min(hypot(dx as f32 - STACK_REACH as f32, dy as f32 - STACK_REACH as f32) * self.cell);
            }
            let height = tile::metres(cliff) * (0.6 + 0.5 * fraction(seed, 0));
            let kind = world.land[map::pixel(self.origin[0] + x, self.origin[1] + y)] >> rock::KIND_BITS;
            if !rock::BEDDED[kind as usize] || height < 18.0 || near < 0.35 * height + 8.0 { continue }
            plants.push(stack(x, y, height.min(95.0), kind, STACKS.len() + seed as usize % (VARIANTS - STACKS.len())));
        }
    }
}

pub fn plants(t: &Tile, world: &Map, banks: &[Bank], snow: &[i32], class: &Class) -> Vec<Plant> {
    const BANDS: usize = 16;
    let (id, origin, bins) = (t.id, t.id.origin(), 16);
    let shade_bins = if t.shade.len() > 1000 { 48 } else { bins };
    let crowns: Vec<_> = t.shade.iter().map(|c| disc(c.x, c.y, c.radius)).collect();
    let reaches: Vec<_> = banks.iter().map(|b| b.bounds(class.clearance)).collect();
    let bed = Bed {
        t, origin, cell: id.cell() as f32, class, snow, banks, shadeward: habitat::shadeward(world, id),
        shade: spatial::grid([0.0; 2], id.side() / shade_bins as f64, shade_bins, &crowns),
        streams: spatial::grid(origin, id.side() / bins as f64, bins, &reaches),
    };
    let mut plants = par::map(BANDS, |k| {
        let (mut patch, mut choices, mut planted, mut seeds) = (world.patch(id), Choices::default(), Vec::new(), Vec::with_capacity(8));
        let mut raise = |seeds: &mut Vec<Seed>| { bed.raise(seeds, &mut patch, &mut choices, &mut planted); seeds.clear() };
        for i in k * MAX_PLANTS / BANDS..(k + 1) * MAX_PLANTS / BANDS {
            seeds.extend(bed.sow(i % SIDE, i / SIDE));
            if seeds.len() == 8 { raise(&mut seeds) }
        }
        if !seeds.is_empty() { raise(&mut seeds) }
        planted
    }).concat();
    if matches!(class.size, Size::Midstory | Size::Ground) {
        bed.scatter_stones(&mut plants);
        uproot(id, bins, &mut plants);
    }
    if class.size == Size::Giant && !t.salt.is_empty() { bed.stacks(world, &mut plants) }
    plants
}
