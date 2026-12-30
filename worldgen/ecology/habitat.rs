//! Growing conditions, shared by ground cover, the distant forest and every plant. They are evaluated at eight points at once, and each stage knows
//! all that the ones before it do.
use super::{Class, OVERSTORY, SALT};
use crate::catalog::layout::{DAMP_DESERT, DAMP_LEAST, DAMP_MOST, DAMP_OVER, HALO, ICE_REACH, ICE_SHIFT, LAPSE, MINERAL_BITS, N, S, SALT_BITS, SALT_SHIFT, SHADE_COOLS, SOIL_BITS, SOIL_SHIFT};
use crate::catalog::simd::{Lanes, I, M, W};
use crate::catalog::{biome::*, rock, tint};
use crate::worldgen::map::{patch::Patch, Map};
use crate::worldgen::{climate::SNOWLINE, noise, shores, spatial::Points, tile::{self, Id}};
use std::array::from_fn;
use std::ops::Deref;

/// A noise field over the world: its offset from the ecology seed and its wavelength in metres.
#[derive(Clone, Copy)]
pub struct Field(pub u64, pub f64);

/// Patches where a noise field climbs from a low to a high.
#[derive(Clone, Copy)]
pub struct Clump(pub Field, pub [f32; 2]);

const GROVES: Field = Field(1, 420.0);
const CHILL: Field = Field(3, 2900.0);
const STANDS: Field = Field(5, 72.0);
const GAPS: Field = Field(6, 23.0);
/// The sizes that these leave out, for open country.
const CLUMPS: [Field; 4] = [Field(9, 6100.0), Field(10, 2300.0), Field(11, 950.0), Field(12, 165.0)];
const SEEPAGE: Field = Field(8, 57.0);
const SPRING: Field = Field(77, 63.0);
const PANS: Field = Field(78, 130.0);
const SANDS: Field = Field(13, 1100.0);
const TURF: Field = Field(77, 8.0);
const SWARD: Field = Field(78, 29.0);
/// Metres before ice from which on plants grow as elsewhere, and within which there are none.
const BARE: [f32; 2] = [420.0, 90.0];

/// Grade, exposure and local relief at the scale of a stand or plant.
pub struct Landforms {
    /// Metres that they are measured over.
    pub span: f32,
    pub slope: W,
    /// How far the ground faces away from the sun, from -1 to 1.
    pub shaded: W,
    pub hollow: W,
    /// How near the ground lies to a brink a few metres off, which sheds its soil.
    pub brink: W,
    /// How near it lies to the foot of a face, which strews it with grit.
    pub foot: W,
}

/// The way to the side that the sun leaves in shade, at the corners of a tile: about as long as one in temperate lands and nothing on the equator.
pub struct Shadeward([[f32; 2]; 4]);

pub fn shadeward(m: &Map, id: Id) -> Shadeward {
    let (o, side) = (id.origin(), id.side());
    Shadeward(from_fn(|k| {
        let p = m.sheet.at(o[0] + (k & 1) as f64 * side, o[1] + (k >> 1) as f64 * side);
        [p.right, p.ahead].map(|way| (2.0 * p.up.z() * way.z()) as f32)
    }))
}

impl Shadeward {
    /// The way at points `u`, `v` cells into the tile. On an edge it depends on that edge's corners alone, which neighbours share.
    #[inline(always)]
    fn at(&self, u: W, v: W) -> [W; 2] {
        let (east, north) = (u / N as f32, v / N as f32);
        let share = [(1.0 - east) * (1.0 - north), east * (1.0 - north), (1.0 - east) * north, east * north];
        from_fn(|axis| (0..4).fold(W::ZERO, |sum, k| sum + share[k] * self.0[k][axis]))
    }
}

/// The landforms `span` metres west, east, south and north of whose middle the ground has these heights.
#[inline(always)]
fn form(z: W, around: [W; 4], span: f32, shade: [W; 2]) -> Landforms {
    let [w, e, s, n] = around;
    let (dx, dy) = ((e - w) / (2.0 * span), (n - s) / (2.0 * span));
    let slope = (dx * dx + dy * dy).sqrt();
    let curvature = ((w - z) + (e - z) + (s - z) + (n - z)) / (4.0 * span);
    let (brink, foot) = breaks(z, around, span, slope);
    Landforms { span, slope, shaded: -(dx * shade[0] + dy * shade[1]) / (0.13 + slope), hollow: curvature / (0.045 + curvature.abs()), brink, foot }
}

/// The brink and the foot. Grit and fallen blocks gather where the uphill face outclimbs the mean slope.
#[inline(always)]
fn breaks(z: W, around: [W; 4], reach: f32, slope: W) -> (W, W) {
    let (low, high) = (around.into_iter().fold(z, W::min), around.into_iter().fold(z, W::max));
    (((z - low) / reach - slope).ramp(0.22, 0.85), ((high - z) / reach - slope).ramp(0.35, 1.10))
}

/// The landforms at eight samples of a raster, from column `i` of row `j` on.
#[inline]
pub fn landforms(height: &[i32], i: usize, j: usize, span: f32, shadeward: &Shadeward) -> Landforms {
    let r = (4.0 / span).clamp(1.0, 3.0) as isize;
    let z = beside(height, i, j, 0, 0);
    let around = |r: isize| [beside(height, i, j, -r, 0), beside(height, i, j, r, 0), beside(height, i, j, 0, -r), beside(height, i, j, 0, r)];
    let u = W::of([0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0]) + (i as f32 - HALO as f32);
    let mut out = form(z, around(1), span, shadeward.at(u, W::all(j as f32 - HALO as f32)));
    if r > 1 { (out.brink, out.foot) = breaks(z, around(r), r as f32 * span, out.slope) }
    out
}

/// The samples so many columns and rows away, or at the edge, in metres.
#[inline(always)]
fn beside(height: &[i32], i: usize, j: usize, columns: isize, rows: isize) -> W {
    let within = |k: isize| k.clamp(0, S as isize - 1) as usize;
    let (row, first) = (within(j as isize + rows) * S, i as isize + columns);
    if first >= 0 && first as usize + 8 <= S { return tile::eight(height, row + first as usize) }
    W::each(|k| tile::metres(height[row + within(first + k as isize)]))
}

/// The landforms at points `u`, `v` cells into a tile.
pub fn landforms_at(height: &[i32], u: W, v: W, z: W, cell: f32, shadeward: &Shadeward) -> Landforms {
    let r = (8.0 / cell).clamp(1.0, 3.0);
    let at = |u: W, v: W| W::each(|k| tile::bilinear(height, u.lane(k) as f64, v.lane(k) as f64));
    form(z, [at(u - r, v), at(u + r, v), at(u, v - r), at(u, v + r)], r * cell, shadeward.at(u, v))
}

/// What decides the habitat at eight points.
pub struct Grounds {
    pub at: Points,
    pub elevation: W,
    /// As `tile::levels` gives it.
    pub water: W,
    pub form: Landforms,
    /// How wet the banks of streams are.
    pub banks: W,
    /// The tile's bytes of salt and of rocky shore.
    pub spray: W,
    pub rocky: W,
    /// Share of snow that lies here at a coarser scale, where one decides it.
    pub snow: Option<W>,
}
impl Deref for Grounds { type Target = Landforms; fn deref(&self) -> &Landforms { &self.form } }

impl Grounds {
    /// A field at the eight points.
    #[inline]
    pub fn noise(&self, f: Field) -> W {
        noise::each(SALT + f.0, |k| tile::from_corner(self.at.x[k], self.at.y[k]).map(|p| p / f.1))
    }

    /// A field at the scale the raster resolves. Unresolved patches blend into their area mean before crown closure is evaluated.
    fn resolved(&self, f: Field) -> W {
        let blur = if self.span > 16.0 { noise::ramp(self.span / f.1 as f32, 0.18, 0.90) } else { 0.0 };
        if blur >= 1.0 { return W::all(0.5) }
        let v = self.noise(f);
        v + (0.5 - v) * blur
    }

    /// How much steeper the faces of the ground are than its slope over `span` metres.
    fn folds(&self) -> f32 {
        let (mut folds, mut scale) = (1.0, self.span);
        while scale > 8.0 { folds += 0.20; scale *= 0.5 }
        folds
    }
}

/// The habitat at eight points, as the ground cover depends on it.
pub struct Habitat<'a> {
    pub patch: &'a Patch<'a>,
    ground: Grounds,
    /// Whether the sea covers the ground.
    sea: M,
    pub salt: W,
    /// Clearance above the water table. Dry inland ground has no waterline.
    pub clearance: W,
    /// °C by which plants fare at this elevation, and by which snow does.
    pub temperature: W,
    chill: W,
    /// As `Patch::kept` has it.
    rain: W,
    pub moisture: W,
    pub riparian: W,
    /// How much of that comes from a river rather than a lake.
    running: W,
    /// Metres that the ground stands over the salt of its basin, and the share of it under a crust of that.
    fresh: W,
    crust: W,
    /// Share of the ground that snow buries through the year.
    pub snow: W,
    pub exposure: W,
    /// Share of loose sand, and of the gravel that the wind has swept bare on the flats between dunes.
    pub loose: W,
    pub pan: W,
    /// How firmly turf holds the soil, and how much steeper that and roots let it lie.
    pub rooted: W,
    pub clothed: W,
    /// Share of the rock that waves keep bare.
    pub washed: W,
    /// Share of the ground under sand that the sea has thrown up.
    beach: W,
    /// Metres from the margin of ice, negative beyond it, how much of a cell or two it covers, and the share of the ground that it has only just left.
    pub ice: W,
    frozen: W,
    barren: W,
}
impl Deref for Habitat<'_> { type Target = Grounds; fn deref(&self) -> &Grounds { &self.ground } }

impl<'a> Habitat<'a> {
    #[inline]
    pub fn new(patch: &'a mut Patch, g: Grounds) -> Habitat<'a> {
        patch.enter(&g.at);
        let patch = &*patch;
        let (elevation, slope, shaded, hollow) = (g.elevation, g.slope, g.shaded, g.hollow);
        let sea = g.water.is(0.0) & elevation.le(0.0);
        let salt = sea.pick(W::all(1.0), shores::acting(g.spray, elevation));
        let wet = g.water.gt(0.0) | g.water.lt(0.0) & g.water.gt(tile::metres(tile::SUNK));
        let clearance = (wet | salt.gt(0.0)).pick(elevation - g.water, W::all(f32::INFINITY));
        // Salt lies in the lowest ground of a basin, and nothing thrives on the shore of a lake that is full of it.
        let fresh = elevation - patch.salt;
        let crust = fresh.ramp(3.4, 2.0) * slope.ramp(0.10, 0.03) * clearance.ramp(0.0, 0.2);
        // The ground that a great river floods each year. A broad cell holds the brink of the valley as well.
        let flooded = (elevation - patch.flood).ramp(4.0 + 0.01 * g.span, 1.0);
        let plain = flooded * slope.ramp(0.16, 0.05) * clearance.ramp(0.0, 0.5);
        // The level of a stream is known no farther than a few metres beside it, where that of a lake or a great river goes on.
        let bank = wet.pick(clearance.ramp(2.8, 0.15) * fresh.ramp(4.0, 9.0) * g.banks.ramp(0.15, 0.0).max(flooded), W::ZERO);
        let (temperature, chill) = (patch.heights.temperature(elevation), patch.heights.chill(elevation) - SHADE_COOLS * (shaded + shaded.atleast(0.0) * slope.atmost(2.0)));
        // Only hollows and seepage lines retain a stream's water beyond the saturated fringe.
        let mut riparian = g.banks;
        let drawn = riparian.gt(bank);
        if drawn.any() {
            let basin = (0.04 + g.noise(SEEPAGE) + 0.42 * hollow + 0.28 * shaded).clamp(0.04, 1.0);
            riparian = drawn.pick(riparian * (basin + (1.0 - basin) * riparian * riparian), riparian);
        }
        // Trees keep to the levees of a flood plain, and tall grass and sedge to what lies between them.
        let levee = if plain.gt(0.0).any() {
            let stands = 0.45 * g.resolved(CLUMPS[1]) + 0.3 * g.resolved(GROVES) + 0.25 * g.resolved(STANDS);
            0.6 * plain * (stands + 0.03 * (elevation - patch.flood + 6.0).clamp(-4.0, 4.0)).ramp(0.50, 0.62)
        } else { W::ZERO };
        let running = riparian.max(levee).max(bank * flooded) * (1.0 - crust);
        let riparian = running.max(bank * (1.0 - crust));
        let retention = 1.0 + 0.44 * hollow + 0.28 * shaded - 0.27 * slope.ramp(0.25, 0.95);
        let rain = patch.kept(temperature);
        let moisture = (rain * retention + 1.45 * riparian + 1.3 * plain).atmost(4.5);
        // The line of snow is ragged, as far as cells tell.
        let ragged = g.span < 512.0 && chill.abs().lt(7.0).any();
        let chance = if ragged { 0.7 * g.noise(CHILL) + 0.3 * g.noise(GROVES) - 0.5 } else { W::ZERO };
        let cold = (chill + 2.8 * noise::ramp(g.span, 512.0, 64.0) * chance).ramp(SNOWLINE + 1.8, SNOWLINE - 1.5);
        let sheds = slope / patch.clings(chill);
        let snow = sea.pick(W::ZERO, if let Some(lying) = g.snow {
            // Finer ground bares what is too steep and gathers snow on the ledges of a bare face. A step that stands alone on an open slope stays buried.
            let share = lying.unit();
            share.max(cold * sheds.ramp(0.80, 0.45)) * sheds.ramp(1.10 + 0.40 * share, 0.56 + 0.40 * share)
        } else {
            // A coarse cell of a mountain still hides walls too steep for snow.
            cold * (sheds * g.folds()).ramp(1.02, 0.64)
        });
        let ice = patch.glaciers(&g.at, elevation, g.span);
        let frozen = (0.5 + ice / (2.0 * ICE_REACH * g.span)).unit();
        // Little grows on recent till, frost-shattered slopes and the shifting gravel of a mountain river.
        let mut barren = W::ZERO;
        if ice.gt(-BARE[0] - 130.0).any() || temperature.lt(2.5).any() {
            let debris = 0.62 * g.resolved(GROVES) + 0.38 * g.resolved(SWARD) - 0.5;
            let till = (ice + 260.0 * debris).ramp(-BARE[0], -BARE[1]);
            let boulders = (temperature - 4.5 * debris - 0.8 * slope.ramp(0.28, 0.75)).step(0.1, -2.5);
            let bars = slope.step(0.43, 0.12) * g.banks.step(0.06, 0.25)
                * (g.banks + 1.32 * debris + 0.13 * hollow).step(0.18, 0.66);
            barren = till.max(temperature.step(2.5, 0.0) * boulders.max(bars));
        }
        let exposure = (0.60 * slope.ramp(0.18, 0.75) - 0.66 * hollow - 0.35 * shaded).unit();
        let loose = patch.sand * (1.0 - riparian.ramp(0.025, 0.43)) * (1.0 - plain.max(crust));
        let pan = if loose.gt(0.0).any() { slope.ramp(0.13, 0.05) * g.noise(PANS).ramp(0.54, 0.66).max(slope.ramp(0.05, 0.02)) } else { W::ZERO };
        let [rooted, clothed] = [patch.turf(temperature), patch.clothed(temperature, elevation)].map(|held| held * (1.0 - loose));
        let mut washed = if (salt * g.rocky).gt(0.0).any() {
            shores::washed(salt, g.rocky, elevation.abs() + 9.0 * (0.6 * g.noise(SWARD) + 0.4 * g.noise(TURF) - 0.5))
        } else { W::ZERO };
        // The sea throws up its sand, but not on the banks of a river that has come down to its level. Where winters are cold hard rock yields little,
        // which lies in stretches.
        let beach = if salt.gt(0.0).any() {
            let low = salt * g.banks.ramp(0.15, 0.0) * (1.0 - g.rocky / 255.0) * elevation.ramp(3.8, 1.2) * slope.ramp(0.28, 0.10);
            let bare = low * patch.hard() * patch.coldest.ramp(16.0, 8.0) * g.noise(SANDS).ramp(0.66, 0.54);
            washed = washed.max(bare);
            low - bare
        } else { W::ZERO };
        Habitat {
            patch, ground: g, sea, salt, clearance, temperature, chill, rain, moisture, riparian, running, fresh, crust,
            snow, exposure, loose, pan, rooted, clothed, washed, beach, ice, frozen, barren,
        }
    }

    /// Share of the ground in a biome. What stands clear of the ice is tundra.
    #[inline(always)]
    pub fn biome(&self, id: u8) -> W { if id == TUNDRA { self.patch.biome(TUNDRA) + self.patch.biome(ICE) } else { self.patch.biome(id) } }

    /// Ground cover and water availability relative to the local climate.
    #[inline]
    pub fn materials(&self) -> [u32; 8] {
        let (slope, snow, loose, ice) = (self.slope, self.snow, self.loose, self.frozen);
        // Turf breaks off in patches along a brink and the foot of a face, never at one distance from them.
        let worn = if self.brink.max(self.foot).gt(0.0).any() { (0.55 * self.noise(TURF) + 0.45 * self.noise(SWARD)).ramp(0.36, 0.60) } else { W::ZERO };
        // Even the slip face of a dune is sand.
        let threshold = 0.51 + 0.62 * loose + self.clothed - 0.21 * self.exposure - self.patch.traits.rock_bias + 0.3 * self.barren;
        let frozen = self.chill.ramp(SNOWLINE + 1.8, SNOWLINE - 1.5);
        let steep = slope + frozen * (slope * self.folds() - slope);
        // Dunes have climbed whatever is not a cliff.
        let buried = loose.ramp(0.1, 0.6) * slope.ramp(2.8, 2.2);
        let rock = (steep.ramp(threshold, threshold + 0.30) * (1.0 - buried)).max(0.8 * self.brink * worn * (1.0 - loose)).max(self.washed)
            * (1.0 - snow) * ice.ramp(1.0, 0.6);
        let bare = (0.8 * self.foot * worn * (1.0 - loose)).max(self.barren) * (1.0 - snow - rock).atleast(0.0);
        let sand = self.beach.max(loose * (1.0 - 0.2 * self.pan)).max(self.crust) * (1.0 - snow - rock - bare).atleast(0.0);
        let rain = self.rain.max(DAMP_DESERT * self.biome(DESERT));
        let damp = self.moisture.ramp(DAMP_LEAST * rain, DAMP_MOST * rain + DAMP_OVER);
        let icy = ice.gt(0.0);
        let texel = unorm(rock, 0, MINERAL_BITS) | unorm(icy.pick(ice, sand), MINERAL_BITS, MINERAL_BITS)
            | unorm(snow * (1.0 - ice), 2 * MINERAL_BITS, MINERAL_BITS)
            | unorm(bare, SOIL_SHIFT, SOIL_BITS) | unorm(damp, SOIL_SHIFT + SOIL_BITS, SOIL_BITS)
            | unorm(self.salt.max(self.crust), SALT_SHIFT, SALT_BITS) | icy.choose(I::all(1 << ICE_SHIFT), I::ZERO);
        texel.array().map(|word| word as u32)
    }

    /// Tree cover from broad groves broken into stands.
    fn groves(&self, vigour: W) -> W {
        let (broad, fine, gap) = (self.resolved(GROVES), self.resolved(STANDS), self.resolved(GAPS));
        let shelter = 0.15 * self.hollow + 0.10 * self.shaded;
        let traits = &self.patch.traits;
        // Towards the treeline the forest breaks up into islands, each as close as before.
        let thin = 1.0 - vigour;
        let seed = 0.54 * broad + 0.31 * fine + 0.15 * gap + shelter - 0.36 * (thin * thin);
        let grove = seed.ramp(traits.grove[0], traits.grove[1]);
        let floodplain = self.riparian * (0.29 + 1.16 * fine + 0.24 * gap + shelter);
        let wood = grove.max(floodplain.ramp(0.11, 0.66));
        // Cold stands stay broken. Elsewhere crowns meet, but for the few places where a storm felled them.
        let broken = wood * (0.07 + 0.93 * (gap + 0.33 * fine).ramp(0.20, 0.78));
        let closed = wood.ramp(0.16, 0.52) * (1.0 - 0.94 * (gap + 0.55 * (1.0 - fine)).ramp(1.18, 1.30));
        let forest = closed + (broken - closed) * self.biome(TAIGA);
        let open = traits.forest.gt(0.0).pick(traits.forest.ramp(0.9, 0.5), W::ZERO);
        if !open.gt(0.0).any() { return forest }
        // Where drought and fire keep trees apart, they stand in clumps of every size and follow water and soil: along streams, in hollows and on
        // slopes sooner than on ridges and flats.
        let clumps = CLUMPS.into_iter().fold(broad + 0.7 * fine + 0.4 * gap - 1.05, |sum, f| sum + self.resolved(f) - 0.5);
        let seed = 0.45 + 0.34 * clumps + 0.5 * self.riparian + 0.13 * self.hollow + 0.06 * self.shaded + 0.10 * self.slope.ramp(0.02, 0.15);
        let thick = ((seed - traits.grove[0]) / (traits.grove[1] - traits.grove[0])).atleast(0.0);
        forest + ((2.2 * thick * thick).atmost(2.0).max(floodplain.ramp(0.11, 0.66)) - forest) * open
    }

    /// Share of the ground that ice, salt and the sea leave to plants of this salt tolerance.
    fn dry_land(&self, shore: [f32; 2]) -> W {
        let sweet = self.fresh.ramp(3.4 + shore[0], 3.4 + 2.0 * shore[1]);
        self.sea.pick(W::ZERO, sweet * (1.0 - self.salt * self.elevation.ramp(shore[1], shore[0])) * (1.0 - self.washed) * (1.0 - self.barren))
    }

    /// Share of the ground on which trees can stand. The wind off the sea leaves the open slopes above it to grass and scrub.
    #[inline]
    pub fn wooded(&self) -> W {
        let blown = self.biome(SEA).ramp(0.05, 0.3) * self.exposure.ramp(0.08, 0.4);
        self.dry_land(OVERSTORY.shore) * self.slope.ramp(1.15, 0.78) * self.clearance.ramp(0.16, 0.72) * (1.0 - self.snow) * (1.0 - 0.9 * blown)
    }

    /// What the distant forest and the plants depend on besides. The canopy and its distant shell share this stocking curve.
    #[inline]
    pub fn woods(&'a self) -> Woods<'a> {
        let (slope, hollow, patch) = (self.slope, self.hollow, self.patch);
        // The lakes of dry lands lose to the air what they gain, and grow too salty for a tree.
        let lake = (self.riparian - self.running) * self.rain.ramp(0.5, 0.2);
        let (temperature, moisture) = (self.temperature, self.moisture - 1.45 * lake);
        // Wind on open slopes stunts trees, and hollows shelter them.
        let vigour = (patch.heights.under(self.elevation) - 1.9 * self.exposure + 0.8 * hollow).ramp(0.0, 3.0);
        let stature = (0.26 + 0.74 * vigour.ramp(0.05, 0.85)) * (1.0 - 0.24 * temperature.ramp(6.0, 13.0));
        let (grove, free) = (self.groves(vigour), self.wooded());
        // Avalanches keep the steep gullies open between ribbons of forest on the ribs.
        let swept = temperature.ramp(6.0, 1.0) * slope.ramp(0.34, 0.52) * hollow.ramp(0.02, 0.40);
        let boreal = vigour.ramp(0.0, 0.24) * (1.0 - 0.96 * swept) * temperature.ramp(15.0, 11.0) * moisture.ramp(0.18, 0.45);
        let temperate = temperature.ramp(3.0, 8.0) * temperature.ramp(30.0, 25.0) * moisture.ramp(0.40, 0.85);
        let tropical = temperature.ramp(12.0, 17.0) * moisture.ramp(0.86, 1.60);
        let dry = temperature.ramp(3.0, 10.0) * moisture.ramp(0.16, 0.55);
        let river = (self.riparian - lake).ramp(0.09, 0.60) * temperature.ramp(0.0, 5.0);
        let wet = boreal.max(temperate).max(tropical);
        // Trees close over any ground that suits them, however slowly they grow.
        let suited = (wet.max(dry) * patch.traits.forest).atmost(1.0);
        let stocked = suited + (suited.ramp(0.12, 0.55) - suited) * (temperate * patch.traits.forest).atmost(1.0);
        // No tree stands in the open on a steppe whose summers are cool, or which lies in the westerlies of the south.
        let (steppe, cooling) = (self.biome(STEPPE), LAPSE * self.elevation);
        let calm = if steppe.gt(0.0).any() {
            1.0 - steppe * (patch.heights.summer - cooling).ramp(13.5, 11.0).max(patch.place()[0].ramp(-37.0, -41.0))
        } else { W::all(1.0) };
        // A steppe whose winters freeze feeds hardly a tree but by its waters.
        let stocked = stocked * calm * (1.0 - 0.9 * steppe * (patch.coldest - cooling).ramp(4.0, -3.0) * moisture.ramp(1.0, 0.5));
        let height = (dry.gt(wet) | river.gt(suited)).pick(W::all(12.0),
            tropical.gt(boreal.max(temperate)).pick(W::all(25.0), boreal.gt(temperate).pick(26.0 * stature, W::all(17.0))));
        let giants = self.biome(MIXED) * patch.rain.ramp(1.3, 2.2) * temperature.ramp(5.0, 9.0) * slope.ramp(0.9, 0.4);
        let cover = (free * grove * stocked.max(0.9 * river * calm)).atmost(1.0);
        Woods { habitat: self, vigour, stature, calm, giants, grove, cover, height: free.gt(0.0).pick(height + 15.0 * giants, W::ZERO) }
    }

    pub fn affinity<const K: usize>(&self, weights: [(u8, impl Lanes); K]) -> W {
        weights.into_iter().fold(W::ZERO, |sum, (id, weight)| sum + self.biome(id) * weight.wide())
    }

    pub fn clumped(&self, weight: W, Clump(f, [low, high]): Clump) -> W {
        if weight.gt(0.0).any() { weight.atleast(0.0) * self.noise(f).ramp(low, high) } else { W::ZERO }
    }

    /// Whether sand decides what lies here.
    pub fn sandy(&self) -> W { self.loose.ramp(0.1, 0.6) }

    /// Where a meadow stands in full flower.
    pub fn spring(&self) -> W { (self.noise(SPRING) + 0.15 * self.slope.ramp(0.05, 0.32)).ramp(0.47, 0.62) }

    /// 1 where snow lies through the year.
    pub fn winter(&self) -> W { self.chill.ramp(SNOWLINE + 2.0, SNOWLINE - 1.0) }

    /// The biome that a roll of the dice picks in a lane where several meet.
    fn dithered(&self, k: usize, mut roll: f32) -> u8 {
        let last = COUNT as u8 - 1;
        (0..last).find(|&id| { let share = self.biome(id).lane(k); let here = roll < share; roll -= share; here }).unwrap_or(last)
    }

    /// The tint of a stone of a kind of rock.
    pub fn stone(&self, k: usize, kind: u8, roll: f32) -> u8 { kind | rock::ZONE[self.dithered(k, roll) as usize] << rock::KIND_BITS }

    /// The tint of a plant, by how far meadows are in flower.
    pub fn tint(&self, k: usize, roll: f32, spring: W) -> u8 {
        let moisture = self.moisture.lane(k);
        match self.dithered(k, roll) {
            DESERT => if self.riparian.lane(k) > 0.15 || moisture > 0.7 { tint::OASIS } else { DESERT },
            _ if moisture < 0.48 && self.temperature.lane(k) > 9.0 => tint::PARCHED,
            BROADLEAF | MIXED | STEPPE if spring.lane(k) > 0.5 => tint::SPRING,
            base => base,
        }
    }
}

/// `v` from 0 to 1 as so many bits of a word.
#[inline(always)]
fn unorm(v: W, shift: u32, bits: u32) -> I { (v * ((1u32 << bits) - 1) as f32).round().int() * I::all(1 << shift) }

/// The habitat and the trees that it carries.
pub struct Woods<'a> {
    habitat: &'a Habitat<'a>,
    /// How well trees grow, from 0 where cold ends them to 1 well below that line, and the height they reach as a share of the tallest, which stand in
    /// cool valleys.
    pub vigour: W,
    pub stature: W,
    /// How far wind lets trees stand in the open, and how well the great conifers of mild, wet coasts do.
    pub calm: W,
    pub giants: W,
    /// How close groves stand before anything stunts or clears them, and the share of the ground under trees.
    pub grove: W,
    pub cover: W,
    /// Metres that the forest is high.
    pub height: W,
}
impl<'a> Deref for Woods<'a> { type Target = Habitat<'a>; fn deref(&self) -> &Habitat<'a> { self.habitat } }

/// Eight spots where something may take root.
pub struct Spots<'a> {
    woods: &'a Woods<'a>,
    /// How near each lies below a wall that sheds blocks onto snow.
    pub crag: W,
    /// °C of the air in the coldest quarter of the year.
    pub coldest: W,
    /// How salty the soil of a basin is.
    pub brine: W,
    /// Share of the rubble that ice has left bare.
    pub till: W,
    /// Share of the ground that the sea leaves to a class of plants.
    pub dry_land: W,
    /// 1 in the lands of spruce, fir and pine, and 0 south of them, about the equator; and 1 only where they reach round the pole.
    pub north: W,
    pub boreal: W,
    /// How dry its woods stand, and how far pines take the place of spruce and fir: there, and in the warm lands of the north.
    pub dry: W,
    pub pines: W,
    /// How well the plants of dry lands fare, from 0 where next to no rain falls, and how much of their water comes with the winter.
    pub brush: W,
    pub wintry: W,
    /// Whether it lies in the Americas, how far in California, and how far in the lands of poppies: Europe, the Mediterranean and the west of Asia.
    pub america: M,
    pub california: W,
    pub poppies: W,
    /// How far the broad leaves among its conifers are those of evergreen oaks.
    pub evergreen: W,
}
impl<'a> Deref for Spots<'a> { type Target = Woods<'a>; fn deref(&self) -> &Woods<'a> { self.woods } }

impl<'a> Spots<'a> {
    pub fn new(h: &'a Woods<'a>, class: &Class, crag: W) -> Spots<'a> {
        let (patch, [latitude, longitude]) = (h.patch, h.patch.place());
        let coldest = patch.coldest - LAPSE * h.elevation;
        let dry = (h.moisture * (1.0 - patch.traits.winter)).ramp(1.2, 0.7);
        Spots {
            crag, coldest, brine: h.fresh.ramp(10.0, 4.5), till: h.ice.lt(-2.0).pick(h.barren, W::ZERO), dry_land: h.dry_land(class.shore),
            north: latitude.ramp(4.0, 14.0), boreal: latitude.ramp(46.0, 56.0), dry, pines: dry.max(latitude.ramp(40.0, 30.0) * h.temperature.ramp(6.0, 10.0)),
            // The ground of a cold winter holds more of the kept rain for them. As `brushOf` in `engine/shaders/ground.slang`.
            brush: (h.moisture * (1.0 + 0.5 * coldest.ramp(6.0, -3.0))).ramp(0.03, 0.14) * patch.rain.ramp(0.03, 0.09), wintry: patch.wintry.ramp(0.3, 1.1),
            america: longitude.lt(-30.0) & longitude.gt(-169.0), california: patch.between([35.0, 43.0], [-125.0, -117.5]),
            poppies: patch.between([24.0, 60.0], [-13.0, 78.0]), evergreen: latitude.ramp(33.0, 28.0), woods: h,
        }
    }
}
