//! Species weights by size class, for eight spots at once. Order matters for deterministic weighted sampling.
use super::habitat::{Clump, Field, Habitat, Spots};
use super::{Class, Size, SALT};
use crate::catalog::{biome::*, joints, rng, simd::W, species::*};
use crate::worldgen::{climate::SNOWLINE, noise, tile};

const BEDS: Field = Field(42, 210.0);
const JOINTS: Field = Field(43, 92.0);
const BROAD_PATCHES: Field = Field(51, 260.0);
const FINE_PATCHES: Field = Field(52, 180.0);
const OUTCROPS: Clump = Clump(Field(53, 140.0), [0.64, 0.88]);
const THICKETS: Field = Field(61, 75.0);
const BLOSSOM_SHRUBS: Clump = Clump(Field(62, 90.0), [0.42, 0.78]);
const BOULDER_FIELDS: Clump = Clump(Field(63, 65.0), [0.7, 0.94]);
const DEADFALL: Clump = Clump(Field(68, 31.0), [0.43, 0.77]);
const REED_BEDS: Clump = Clump(Field(65, 7.5), [0.38, 0.62]);
const HAZEL_COPSES: Clump = Clump(Field(66, 11.0), [0.28, 0.65]);
pub const AGE: Field = Field(76, 34.0);
const COHORT: Field = Field(67, 39.0);
const COPPICE: Field = Field(69, 13.0);
const BEDSIDE: Field = Field(70, 5.0);
const MEADOWS: Clump = Clump(Field(74, 36.0), [0.42, 0.78]);
const BLOOMS: Clump = Clump(Field(79, 8.4), [0.42, 0.68]);
const SCREE: Field = Field(72, 18.0);
/// Stones come to rest against each other.
const HEAPS: Clump = Clump(Field(82, 7.0), [0.50, 0.74]);
const FERNS: Clump = Clump(Field(75, 5.8), [0.38, 0.65]);
const RUNNERS: Clump = Clump(Field(78, 3.3), [0.35, 0.66]);
const COBBLE_BARS: Clump = Clump(Field(73, 3.4), [0.34, 0.80]);

/// A species for a spot, how well it grows there from 0 to 1, and its height range in metres.
#[derive(Clone, Copy)]
pub struct Pick { pub species: u8, pub viability: f32, pub height: [f32; 2] }

/// A species, the sum of the weights up to its own, and its height range before a factor.
struct Choice { species: u8, cumulative: W, height: [f32; 2], by: W }

/// Reuse the same short list for the whole planting pass.
#[derive(Default)]
pub struct Choices { entries: Vec<Choice>, total: W }

impl Choices {
    fn clear(&mut self) { self.entries.clear(); self.total = W::ZERO }
    fn add(&mut self, kind: u8, weight: W) { self.add_sized(kind, PROFILES[kind as usize].height, weight) }
    fn add_grown(&mut self, kind: u8, by: W, weight: W) { self.add_scaled(kind, PROFILES[kind as usize].height, by, weight) }
    fn add_sized(&mut self, kind: u8, height: [f32; 2], weight: W) { self.add_scaled(kind, height, W::all(1.0), weight) }
    fn add_scaled(&mut self, species: u8, height: [f32; 2], by: W, weight: W) {
        if !weight.gt(0.0).any() { return }
        self.total += weight.atleast(0.0);
        self.entries.push(Choice { species, cumulative: self.total, height, by });
    }

    fn pick(&self, k: usize, rank: f32, roll: f32) -> Option<Pick> {
        let total = self.total.lane(k);
        if rank >= total { return None }
        let c = self.entries.iter().find(|c| { let sum = c.cumulative.lane(k); sum > 0.0 && sum >= roll * total })?;
        Some(Pick { species: c.species, viability: total.min(1.0), height: c.height.map(|h| h * c.by.lane(k)) })
    }
}

/// Full weight between the two of `full`, fading to nothing at `none`.
#[inline(always)]
fn band(value: W, none: [f32; 2], full: [f32; 2]) -> W { value.ramp(none[0], full[0]) * value.ramp(none[1], full[1]) }

/// What grows at each spot. `shade` is the light that older trees take.
pub fn candidates(h: &Spots, class: &Class, shade: W, c: &mut Choices, rank: [f32; 8], variation: [u64; 8]) -> [Option<Pick>; 8] {
    let (size, land) = (class.size, h.dry_land);
    let mut open = land.gt(0.0) | h.till.gt(0.0);
    if size == Size::Midstory { open = open | h.washed.gt(0.0) | h.salt.gt(0.0) & tropics(h).gt(0.0) }
    if !open.any() { return [None; 8] }
    let free = land * h.clearance.ramp(0.06, 0.38);
    let bank = h.clearance.ramp(1.75, 0.11);
    let roll = variation.map(rng::unit);
    c.clear();
    match size {
        Size::Giant => giants(h, c, free),
        Size::Overstory | Size::Canopy => {
            let (cover, dominant) = (h.cover, size == Size::Overstory);
            // Test tree recruitment before considering the rock in a vacant gap.
            let density = if dominant { cover * (0.74 + 0.26 * cover) } else { cover * (1.0 - 0.22 * shade) };
            // Wide crowns shade out recruits even before the canopy closes.
            let stocking = density * (1.0 - h.biome(BROADLEAF) * if dominant { 0.08 } else { 0.36 } - h.giants * (0.40 + 0.32 * shade));
            let mortality = (0.017 + 0.045 * h.exposure + 0.019 * shade) * 0.6 * (1.0 - 0.45 * h.winter());
            let stocked = open & W::of(rank).lt(stocking);
            let living = stocked & W::of(roll).ge(mortality);
            if living.any() { canopy(h, c, dominant, shade) }
            let mut found = std::array::from_fn(|k| {
                if !stocked.lane(k) { return None }
                let (viability, mortality) = (density.lane(k), mortality.lane(k));
                if !living.lane(k) { return Some(Pick { species: BROKEN_SNAG, viability, height: PROFILES[BROKEN_SNAG as usize].height }) }
                Some(Pick { viability, ..c.pick(k, 0.0, cohort(h, k, (roll[k] - mortality) / (1.0 - mortality), variation[k]))? })
            });
            let vacant = open & !stocked;
            if dominant && vacant.any() {
                c.clear();
                outcrops(h, c, free, land);
                for k in (0..8).filter(|&k| vacant.lane(k)) { found[k] = c.pick(k, (rank[k] - stocking.lane(k)) / (1.0 - stocking.lane(k)), roll[k]) }
            }
            return found;
        }
        Size::Midstory => {
            midstory(h, c, free, shade);
            boulders(h, c, free, bank);
        }
        Size::Understory => understory(h, c, free, shade, bank),
        Size::Ground => ground_cover(h, c, free, shade),
    }
    std::array::from_fn(|k| if open.lane(k) { c.pick(k, rank[k], roll[k]) } else { None })
}

/// Most seeds come from one of four nearby parents. Sample a parent, never their mean, so even a species at the end of the list keeps its share.
fn cohort(h: &Spots, k: usize, roll: f32, variation: u64) -> f32 {
    if roll < 0.24 { return roll / 0.24 }
    let [x, y] = tile::from_corner(h.at.x[k], h.at.y[k]).map(|p| p / COHORT.1);
    let stray = noise::unit2(rng::mix(variation));
    let i = (0.8 * x + 0.6 * y + stray[0] as f64).floor() as i64;
    let j = (0.8 * y - 0.6 * x + stray[1] as f64).floor() as i64;
    rng::unit(noise::hash(SALT + COHORT.0, i, j))
}

/// Where conifers seed themselves: cold, mixed and dry woods, and high ground under the treeline, in the north.
fn conifers(h: &Spots) -> W {
    let high = 1.0 - h.affinity([JUNGLE, SAVANNA, TUNDRA].map(|id| (id, 1.0)));
    let woods = h.biome(TAIGA) + (0.5 + 0.5 * h.pines) * h.biome(MIXED)
        + h.dry * h.affinity([(BROADLEAF, W::all(0.3)), (LAUREL, W::all(0.4)), (MAQUIS, 0.45 + 0.45 * frosty(h))]);
    h.north * woods.max(high * h.temperature.ramp(8.0, 3.5))
}

/// Where trees shed their leaves in winter, which none does in the south.
fn deciduous(h: &Spots) -> W {
    let mixed = (0.62 - 0.45 * h.pines) * (1.0 - h.evergreen);
    let [all, sea, steppe, maquis, laurel, taiga] = [1.0, 0.7, 0.8, 0.35, 0.22, 0.10].map(W::all);
    h.affinity([(BROADLEAF, all), (MIXED, mixed), (SEA, sea), (STEPPE, steppe), (MAQUIS, maquis), (LAUREL, laurel), (TAIGA, taiga)])
        * band(h.temperature, [2.0, 24.0], [6.5, 17.0]) * h.north
}

/// How many of those trees survive a winter. Where oaks and hazels freeze only birches are left.
fn hardy(h: &Spots) -> W { h.coldest.ramp(-21.0, -14.0) }

/// Where frost keeps evergreen oaks from the scrub, and pine and juniper take their place.
fn frosty(h: &Spots) -> W { h.coldest.ramp(1.0, -5.0) }

fn tropics(h: &Spots) -> W {
    h.affinity([(JUNGLE, W::all(1.0)), (SAVANNA, W::all(0.5)), (SEA, h.temperature.ramp(17.0, 21.0))]) * h.temperature.ramp(10.0, 16.0)
}

/// Where the dry season is long and hot.
fn arid(h: &Spots) -> W { h.affinity([(DESERT, 1.0), (SAVANNA, 0.45), (STEPPE, 0.35), (MAQUIS, 0.35)]) }

/// Where winter spares the palms of oases.
fn frostless(h: &Spots) -> W { h.coldest.ramp(6.0, 11.0) }

/// The weight of a ledge.
fn cliff(h: &Spots, free: W) -> W {
    // Sand and turf lie too steeply for their slope alone to tell of rock.
    let held = 2.0 * h.sandy() + h.clothed;
    // In the cold the bedrock itself stands out of the snow.
    let wall = free * h.slope.ramp(0.43 + held, 0.87 + held) * (1.0 - h.winter()) * scanned(h);
    if !wall.gt(0.0).any() { return W::ZERO }
    // Resistant beds follow tilted contours, interrupted by gullies across the dip.
    let layer = (h.elevation + 82.0 * h.noise(BEDS)) / 114.0;
    let bed = (layer - layer.int().float() - 0.5).abs().ramp(0.39, 0.12);
    let bare = (0.09 + 0.91 * bed) * (0.18 + 0.82 * h.noise(JOINTS).ramp(0.24, 0.66));
    wall * broken(h, wall) * bare.max(h.slope.ramp(0.80, 1.31))
}

/// How well a scan fits here: on broken ground of massive rock, clear of the brink that it would stand above and of a smooth wall.
fn scanned(h: &Spots) -> W { h.patch.layered.pick(W::ZERO, (1.0 - h.brink) * h.slope.ramp(2.0, 1.4)) }

/// Ledges and rubble come from where the joints have closed up. Tells nothing where they have no `weight` anyway.
fn broken(h: &Spots, weight: W) -> W {
    W::each(|k| {
        if weight.lane(k) <= 0.0 { return 0.0 }
        let [jointed, _] = joints::kinds([h.at.x[k], h.at.y[k], h.elevation.lane(k) as f64]);
        0.45 * (1.0 - jointed) + jointed
    })
}

fn giants(h: &Spots, c: &mut Choices, free: W) {
    // Even thin sand hides all but the steepest walls.
    let sandless = 1.0 - h.loose.ramp(0.0, 0.15) * h.slope.ramp(1.7, 1.2);
    let (wall, steep) = (free * scanned(h), (h.slope - h.clothed).ramp(0.48, 0.91));
    c.add(CLIFF_BUTTRESS, wall * broken(h, wall * steep) * (1.0 - h.winter()) * steep * 0.66 * sandless);
    c.add(JUNGLE_EMERGENT, free * h.temperature.ramp(12.0, 18.0) * h.moisture.ramp(1.0, 1.8) * h.slope.ramp(0.55, 0.25) * 0.85 * h.biome(JUNGLE));
}

fn canopy(h: &Spots, c: &mut Choices, dominant: bool, shade: W) {
    let (broad, fine) = (h.noise(BROAD_PATCHES), h.noise(FINE_PATCHES));
    let water = h.riparian.ramp(0.13, 0.81);
    let shelter = (0.48 + h.hollow * 0.63 + h.shaded * 0.45).unit();
    let ridge = h.exposure;
    let sun = 1.0 - 0.88 * shade;
    let wet = h.moisture.ramp(0.39, 1.06);
    let cold = h.winter();
    let cool = conifers(h) * (1.0 - 0.85 * cold * h.clearance.ramp(1.9, 0.4));
    let shedding = deciduous(h);
    let mild = shedding * hardy(h);
    let birch = shedding - mild;
    // Beeches ask for milder winters than oaks do.
    let beech = h.coldest.ramp(-9.0, -3.0);
    // The cool woods of the south are evergreen too, up to where trees end.
    let laurel = (h.biome(LAUREL) + (1.0 - h.north) * h.biome(MIXED)) * h.temperature.ramp(4.0 * h.north, 5.0 + 4.0 * h.north);
    let tropical = tropics(h);
    let jungle = tropical * h.moisture.ramp(0.7, 1.5) * 2.5;
    // Willow and alder line the rivers of dry lands that freeze in winter.
    let lined = arid(h) * (1.0 - frostless(h)) * h.temperature.ramp(2.0, 6.0);
    // Broad crowns break under the snow that spires shed.
    let pine = cool * (1.0 - 0.72 * cold) * (0.10 + ridge * 1.34 + 0.55 * broad.ramp(0.32, 0.72) + 1.2 * h.pines) * sun;
    let fir = cool * (0.42 + 0.95 * shelter + 0.42 * water) * (0.23 + 0.77 * wet) * (1.0 - h.pines);
    // Stands of one age rise and fall across a valley.
    let stature = h.stature * (1.0 + (0.6 + 0.4 * cold) * (0.62 * h.noise(COHORT) - 0.34));
    if dominant {
        // Redwoods keep to California. Elsewhere firs and spruces grow almost as tall.
        c.add(REDWOOD, h.california * h.giants * (5.1 + 4.2 * shelter));
        c.add_sized(BOREAL_SPRUCE, [28.0, 50.0], (1.0 - h.california) * h.giants * (1.6 + 2.4 * shelter));
        c.add(OLD_OAK, mild * wet * (0.35 + 0.9 * fine.ramp(0.63, 0.89)));
        c.add_grown(BOREAL_SPRUCE, stature, fir * 1.35);
        c.add_grown(ALPINE_PINE, stature, pine * 1.16);
        c.add(OAK, (mild + 0.45 * laurel) * (1.30 - 0.66 * water));
        c.add(JUNGLE_CANOPY, jungle + 0.55 * laurel * wet);
        c.add(WILLOW, (mild + lined) * water * 1.1);
    } else {
        c.add_grown(SILVER_FIR, stature, fir * (0.84 + shade));
        c.add_scaled(ALPINE_PINE, [7.0, 15.0], stature, pine);
        c.add(FOREST_BEECH, mild * beech * wet * (0.65 + shelter * 0.53 + shade));
        c.add(MAPLE, 0.8 * mild * (1.0 - beech) * wet);
        c.add(JUNGLE_LAUREL, (jungle + 1.5 * laurel) * (0.92 + shade));
        c.add(ALDER, (mild + lined + cool * (1.0 - cold)) * water * (1.18 + 0.92 * fine));
    }
    // They reach the edge of the woods in the far north, and not on the mountains south of it.
    c.add(SILVER_BIRCH, ((0.62 * mild + 0.36 * cool * (1.0 - cold) * h.boreal) * wet * broad.ramp(0.31, 0.71) + 1.2 * birch) * sun);
    let scrub = h.affinity([(MAQUIS, 1.0), (STEPPE, 0.7), (SAVANNA, 0.2)]) * water.ramp(0.62, 0.04) * h.temperature.ramp(4.0, 9.0);
    c.add(SCRUB_OAK, scrub * (0.9 + 1.2 * broad + shade) * (1.0 - frosty(h)));
    c.add_sized(ALPINE_PINE, [3.0, 8.0], 0.8 * h.north * scrub * frosty(h) * sun);
    // Oaks that keep their leaves share the highlands about the tropics with pines, and line the rivers of dry lands in the south.
    c.add_sized(SCRUB_OAK, [7.0, 16.0], 0.75 * h.evergreen * h.biome(MIXED) * h.temperature.ramp(3.0, 8.0)
        + (1.0 - h.north) * h.affinity([(STEPPE, 1.0), (MAQUIS, 0.6), (SAVANNA, 0.3)]) * (0.25 + water) * h.temperature.ramp(6.0, 12.0));
    c.add(CYPRESS, h.biome(MAQUIS) * h.temperature.ramp(5.0, 11.0) * (0.24 + ridge + fine) * 0.7);
    let blossom = (0.76 * broad + 0.24 * fine).ramp(0.38, 0.64);
    c.add(CHERRY, laurel * 0.32 * blossom * sun);
    c.add(MAPLE, 0.75 * laurel * (1.2 - blossom) + 0.28 * mild * wet * fine);
    c.add(TROPICAL_PALM, (h.affinity([(DESERT, 1.0), (SAVANNA, 0.45)]) * water * (0.49 + 1.63 * h.riparian) * frostless(h)
        + tropical * (0.06 + 0.9 * water + 1.1 * h.salt)) * sun);
    c.add(ACACIA, h.temperature.ramp(11.0, 18.0) * h.coldest.ramp(1.0, 7.0)
        * (h.biome(DESERT) * (1.5 - 1.2 * h.riparian) + h.biome(SAVANNA) * (1.9 - 0.9 * wet)));
}

fn outcrops(h: &Spots, c: &mut Choices, free: W, dry: W) {
    c.add(CLIFF_LEDGE, cliff(h, free));
    let outcrop = settled(h) * scanned(h) * dry * h.slope.ramp(0.83, 0.39) * 0.46 * (1.0 - 0.85 * h.rooted);
    c.add(LARGE_OUTCROP, (1.0 - h.winter()) * (outcrop * broken(h, outcrop) * h.slope.ramp(0.22, 0.58) * 0.50 * h.noise(FINE_PATCHES).ramp(0.31, 0.72)
        + h.clumped(outcrop, OUTCROPS) * 0.16 * h.slope.ramp(0.03, 0.14)));
}

fn midstory(h: &Spots, c: &mut Choices, free: W, shade: W) {
    let (cover, regeneration) = (h.cover, h.noise(COPPICE));
    let opening = 1.0 - (shade - 0.39).abs() * 1.1;
    // Seedlings race to fill the light that a fallen tree lets in.
    let young = (cover * (0.04 + 0.81 * regeneration.ramp(0.36, 0.73)) * opening).max(0.62 * cover * cover.ramp(0.6, 0.9) * shade.ramp(0.42, 0.12));
    // The stumps of storms and old age stand in the gaps that they made.
    c.add_sized(BROKEN_SNAG, [0.9, 3.6], 0.14 * free * cover.ramp(0.4, 0.8) * shade.ramp(0.42, 0.12));
    let (tropical, arid, shedding, evergreen) = (tropics(h), arid(h), deciduous(h), conifers(h));
    // No conifer roots in ground that stands full of water.
    let conifer = evergreen / (evergreen + shedding + tropical + 0.05) * h.clearance.ramp(0.4, 1.1);
    let living = h.temperature.ramp(-0.5, 2.5);
    c.add_sized(SCRUB_OAK, [2.6, 5.1], young * 0.9 * (1.0 - frosty(h)) * h.affinity([(MAQUIS, 1.0), (STEPPE, 1.0)]));
    let saplings = young * (1.0 - arid);
    c.add(YOUNG_FIR, saplings * conifer * (0.69 + 0.74 * shade));
    c.add(SAPLING, saplings * (1.0 - conifer) * (1.0 - 0.45 * tropical));
    // The tips of small trees break the snow of open slopes, in drifts of seed.
    let tips = free * h.winter() * h.snow * cover.ramp(0.6, 0.1) * h.vigour.ramp(0.0, 0.3);
    c.add_sized(YOUNG_FIR, [0.8, 3.2], 0.24 * tips * regeneration.ramp(0.36, 0.70));
    c.add_sized(SILVER_FIR, [3.0, 9.0], 0.10 * tips * regeneration.ramp(0.30, 0.62));
    // A mantle of thorn and hazel closes the foot of a wood where it meets the light.
    let mantle = free * cover.ramp(0.06, 0.24) * cover.ramp(0.93, 0.52) * (shedding + 0.6 * conifer) * living * (0.35 + 0.65 * regeneration.ramp(0.25, 0.6));
    c.add_sized(HAWTHORN, [2.2, 5.2], 0.80 * mantle * (1.0 - conifer) * hardy(h));
    c.add_sized(HAZEL, [1.8, 3.2], 0.45 * mantle * (1.0 - conifer) * hardy(h));
    c.add_sized(YOUNG_FIR, [1.2, 4.5], 0.50 * mantle * conifer);
    c.add(TREE_FERN, young * (tropical + 0.5 * h.biome(LAUREL)) * h.moisture.ramp(0.9, 1.6) * (0.20 + 0.31 * shade));
    c.add_sized(ACACIA, [2.6, 5.4], young * h.coldest.ramp(1.0, 7.0) * h.affinity([(DESERT, 1.0), (SAVANNA, 0.7)]) * (1.0 - shade));
    // Columns of cactus stand in the warm deserts of the Americas, most of them on stony slopes, where frost does not pool.
    c.add(SAGUARO, h.america.pick(free * h.biome(DESERT) * h.brush * h.coldest.ramp(6.0, 10.0) * h.slope.ramp(0.9, 0.5) * regeneration.ramp(0.30, 0.65)
        * (1.0 - h.sandy()) * (0.02 + 0.06 * h.slope.ramp(0.03, 0.20)), W::ZERO));
    let bank = free * h.riparian.ramp(0.35, 0.82) * living * h.slope.ramp(0.76, 0.32) * regeneration.ramp(0.23, 0.60);
    let temperate = 1.0 - tropical - arid;
    c.add_sized(ALDER, [3.5, 8.0], bank * temperate * 0.53);
    // Bushes lean out over the edge of still water, and hide it in places.
    let edge = free * band(h.clearance, [0.10, 1.9], [0.25, 0.8]) * h.temperature.ramp(1.0, 6.0) * temperate
        * h.noise(THICKETS).ramp(0.34, 0.54) * (1.0 - h.salt);
    c.add_sized(ALDER, [2.2, 4.6], 1.1 * edge);
    c.add_sized(TROPICAL_PALM, [3.5, 9.0], bank * (tropical * 0.28 + h.biome(DESERT) * 0.58 * frostless(h)));
    let bamboo = free * h.biome(LAUREL) * h.temperature.ramp(6.0, 10.0) * h.moisture.ramp(0.82, 1.52) * regeneration.ramp(0.55, 0.79);
    c.add(RIVER_BAMBOO, bamboo * (0.12 * cover + h.riparian + 0.67 * h.hollow.atleast(0.0)));
    let tidal = tropical * h.salt * h.slope.ramp(0.26, 0.07) * band(h.elevation, [0.02, 2.70], [0.12, 1.04]);
    c.add(RED_MANGROVE, tidal * regeneration.ramp(0.43, 0.68) * 1.15);
    let scrub = free * h.exposure.ramp(0.18, 0.61) * regeneration.ramp(0.49, 0.72) * h.moisture.ramp(0.27, 0.66) * band(h.temperature, [0.5, 14.0], [2.0, 8.0])
        * (1.0 - tropical - h.biome(TUNDRA) - h.biome(SEA)).atleast(0.0);
    c.add_sized(ALPINE_PINE, [3.0, 7.5], scrub * 0.34 * h.north * h.calm * (1.0 - shade));
}

/// Broken ribs of bedrock stand above the whitewater on steep, shallow reaches.
pub fn rapid_outcrops(h: &Spots, grade: W, rank: [f32; 8]) -> [Option<Pick>; 8] {
    let lip = grade.ramp(0.13, 0.55);
    let rubble = h.noise(SCREE).ramp(0.26, 0.61);
    let torrent = h.riparian * grade.ramp(0.02, 0.08) * (1.6 * rubble + 1.2 * lip);
    let stands = W::of(rank).lt(h.patch.traits.rock_bias * torrent) & (-h.clearance).le(3.1 + 4.4 * lip);
    let wall = -0.35 * h.clearance * lip;
    std::array::from_fn(|k| stands.lane(k).then(|| Pick { species: LARGE_OUTCROP, viability: 1.0, height: [1.9, 5.8].map(|h| h + wall.lane(k)) }))
}

/// Dunes bury their stones. Only the gravel between them keeps any.
fn settled(h: &Spots) -> W { 1.0 - h.sandy() * (1.0 - h.pan) }

fn boulders(h: &Spots, c: &mut Choices, free: W, bank: W) {
    if h.slope.gt(0.68).any() { c.add_sized(CLIFF_LEDGE, [2.1, 5.4], cliff(h, free) * h.slope.ramp(0.68, 1.08) * 0.36) }
    // Plains are of silt and sand, and so is the dry floor of a sea.
    let uneven = h.slope.ramp(0.06, 0.20);
    let rough = (uneven * h.exposure.ramp(0.19, 0.69)).max(h.slope.ramp(0.21, 0.62)) * (1.0 - 0.95 * h.rooted);
    let belt = h.clumped(rough * 0.64 + 0.22 * uneven * h.biome(TUNDRA), BOULDER_FIELDS);
    let wash = h.noise(SCREE).ramp(0.46, 0.68);
    // Desert stones keep to the fields below their outcrops.
    let (desert, settled, snowless) = (h.biome(DESERT), settled(h), 1.0 - h.snow);
    let stones = free * h.slope.ramp(1.04, 0.54) * settled
        * (belt * (1.0 - desert * (1.0 - belt)) + wash * (1.0 - desert) * (0.43 * rough + 0.19 * h.riparian + 0.66 * bank));
    let heaps = h.clumped(W::all(1.0), HEAPS);
    let heaped = 2.5 * stones * heaps;
    c.add(MOSSY_BOULDER, heaped * broken(h, heaped).atleast(0.03) * snowless);
    // Blocks heap up at the foot of a face.
    c.add_sized(MOSSY_BOULDER, [0.4, 2.8], free * h.foot * settled * snowless * heaps * (0.9 - 0.7 * h.rooted));
    c.add_sized(MOSSY_BOULDER, [0.5, 3.2], free * h.crag * h.slope.ramp(1.1, 0.8) * 0.5);
    // Ice drops all it has carried where it ends.
    c.add_sized(MOSSY_BOULDER, [0.4, 3.4], h.till * h.clearance.ramp(0.06, 0.38) * h.slope.ramp(1.0, 0.6) * (0.10 + 0.45 * heaps));
    // Waves strew them over a rocky shore.
    c.add_sized(MOSSY_BOULDER, [0.6, 2.8], h.washed * h.elevation.ramp(-1.6, 0.0) * h.slope.ramp(1.3, 0.8) * heaps * 0.9 * snowless);
}

/// How far the wind off a sea keeps plants down to a close mat.
fn swept(h: &Habitat) -> W { h.affinity([(SEA, 1.0), (TUNDRA, 0.6)]) }

/// No herd climbs steep ground, where the grass stands in rank tussocks.
fn rank_tussocks(h: &Spots, c: &mut Choices, free: W, shade: W, bedside: W, height: [f32; 2]) {
    let rank = free * shade.ramp(0.55, 0.10) * h.temperature.ramp(SNOWLINE, SNOWLINE + 3.0) * h.slope.ramp(0.28, 0.60) * h.slope.ramp(1.3, 0.9)
        * bedside.ramp(0.25, 0.65) * (1.0 - 0.95 * swept(h));
    c.add_sized(STEPPE_TUSSOCK, height, 0.45 * rank);
    c.add_sized(TUFTED_SEDGE, height, 0.40 * rank * h.moisture.ramp(0.31, 0.94));
    c.add_sized(ALPINE_HEATHER, height, 0.15 * rank);
}

/// Where dwarf shrubs close to mats, from 0 to 1, as `matting` in `engine/shaders/ground.slang` lays their shade.
fn matting(h: &Spots) -> W {
    let octave = |side: f64, bits: u32| W::each(|k| {
        let [x, y] = [h.at.x[k] / side, h.at.y[k] / side];
        let corner = |i: i64, j: i64| {
            let [column, row] = [x.floor() as i64 + i, y.floor() as i64 + j].map(|at| at as u32 & ((1 << bits) - 1));
            joints::unit16(joints::hash(column | row << bits))
        };
        let [u, v] = [x, y].map(|at| noise::smoothstep(noise::over(at) as f32));
        noise::bilerp(corner(0, 0), corner(1, 0), corner(0, 1), corner(1, 1), u, v)
    });
    0.42 * octave(256.0, 7) + 0.48 * octave(32.0, 10) + 0.30 * octave(8.0, 12) - 0.10
}

fn understory(h: &Spots, c: &mut Choices, free: W, shade: W, bank: W) {
    rank_tussocks(h, c, free, shade, h.noise(BEDSIDE), [0.70, 1.25]);
    let (grove, patch) = (h.grove, h.noise(THICKETS));
    let thicket = (h.noise(COPPICE) + 0.33 * patch).ramp(0.65, 0.91);
    let suitable = free * h.slope.ramp(1.04, 0.47);
    let live = suitable * h.temperature.ramp(-3.0, 0.5) * (1.0 - 0.96 * h.biome(SEA));
    let wet = h.moisture.ramp(0.45, 1.13);
    let mild = h.temperature.ramp(0.5, 6.0);
    let (tropical, arid, desert, tundra) = (tropics(h), arid(h), h.biome(DESERT), h.biome(TUNDRA));
    let forest = shade.ramp(0.13, 0.60);
    let sun = 1.0 - forest;
    let shelter = h.hollow.max(h.riparian);
    let edge = (4.0 * grove * (1.0 - grove)).max(shelter);
    let river = h.riparian.ramp(0.31, 0.86).max(bank * (1.0 - h.salt));
    // How tall shrubs grow against those below the trees. The colder the summer the lower, for what stands out of the snow freezes.
    let low = 0.2 + 0.8 * h.temperature.ramp(-2.5, 3.0);
    let apart = h.america.pick(W::ZERO, W::all(1.0));
    let willow = live * (0.16 + 1.24 * thicket) * (1.0 - 0.37 * shade) * (1.0 - 0.86 * tropical - desert * frostless(h) * apart);
    c.add_grown(BANK_WILLOW, low, willow * river * (0.31 + 0.69 * mild));
    c.add_scaled(BANK_WILLOW, [0.7, 2.0], low, willow * 0.30 * tundra * patch.ramp(0.40, 0.66));
    c.add(TAMARISK, live * desert * thicket * h.moisture.ramp(0.14, 0.64) * (0.12 + 1.28 * river) * apart);
    let woodland = 1.0 - h.affinity([(STEPPE, 1.0), (SAVANNA, 0.8), (TUNDRA, 1.0)]) * (1.0 - forest);
    // Shrubs and bracken fall away from a wood to the open grass.
    let thicket = thicket.max(0.8 * edge * sun);
    let shrub = live * (1.0 - desert) * woodland * wet * mild * thicket * (0.74 * edge + 0.26 * forest + 0.96 * tropical);
    c.add(LUSH_SHRUB, shrub * (0.74 - 0.28 * shade));
    c.add(BLOSSOM_SHRUB, h.clumped(shrub * sun * h.affinity([(LAUREL, 0.60), (MAQUIS, 0.40), (BROADLEAF, 0.10)]), BLOSSOM_SHRUBS));
    let copse = live * woodland * wet * (0.12 * forest + 0.51 * edge) * 1.1 * deciduous(h) * hardy(h);
    c.add(HAZEL, h.clumped(copse, HAZEL_COPSES));
    let fern = live * (1.0 - arid) * wet * h.temperature.ramp(0.0, 3.5) * (0.26 * shelter + 0.67 * forest + 0.80 * sun * edge);
    c.add(JUNGLE_FERN, h.clumped(fern * (1.36 * tropical), FERNS));
    let bracken = fern * (1.0 - tropical) * (0.65 + 1.1 * h.affinity([(MIXED, 1.0), (LAUREL, 0.6), (BROADLEAF, 0.4)]));
    c.add_sized(WOOD_FERN, [0.47, 1.04], h.clumped(bracken, FERNS));
    let windfall = free * h.slope.ramp(0.63, 0.16) * grove.ramp(0.2, 0.6) * (forest * (0.057 + 0.07 * shelter) + 0.05 * sun * edge) * h.cover.ramp(0.15, 0.5);
    c.add(FALLEN_LOG, h.clumped(windfall * (1.0 - h.winter()), DEADFALL));

    let heath = live * sun * h.moisture.ramp(0.17, 0.54) * band(h.temperature, [-4.0, 14.0], [-0.5, 6.5])
        * h.exposure.ramp(0.07, 0.48).max(0.7 * tundra).max(0.5 * h.biome(STEPPE) * thicket);
    // Mats of them share the open ground with turf where winters are hard, and others with straw where summers are dry.
    let (hard, dry) = (h.patch.heath(h.temperature, h.elevation), h.patch.garrigue(h.temperature));
    let thrives = live * sun * hard.max(dry);
    let mats = if thrives.gt(0.0).any() { let least = 0.85 - 0.35 * thrives; matting(h).ramp(least - 0.06, least + 0.06) } else { W::ZERO };
    let (heathy, frosted) = (mats * dry.lt(hard).pick(W::all(1.0), W::ZERO), frosty(h));
    let scrubby = mats - heathy;
    c.add(BLOSSOM_SHRUB, scrubby * (1.0 - frosted) * patch.ramp(0.30, 0.56));
    c.add(DESERT_SCRUB, scrubby * (1.0 - frosted) * patch.ramp(0.56, 0.30));
    c.add(SAGEBRUSH, scrubby * frosted * patch.ramp(0.30, 0.56));
    c.add_grown(ALPINE_HEATHER, low, heath * patch.ramp(0.46, 0.76) * (0.32 + 0.94 * thicket) + heathy * patch.ramp(0.30, 0.56));
    c.add_grown(MOUNTAIN_JUNIPER, low, (heath + 0.35 * live * sun * h.biome(MAQUIS)) * thicket * patch.ramp(0.58, 0.18) * (1.0 - 0.6 * tundra) + (heathy + scrubby * frosted) * patch.ramp(0.56, 0.30));
    let apron = live * desert * (1.0 - shade) * h.moisture.ramp(0.21, 0.52) * patch.ramp(0.43, 0.69) * apart;
    c.add_sized(TAMARISK, [0.41, 1.17], apron * (0.14 + 0.73 * thicket));
    // Low bushes that bear salt ring a pan.
    c.add_sized(DESERT_SCRUB, [0.35, 0.95], 0.5 * live * sun * h.brine * patch.ramp(0.30, 0.55) * h.temperature.ramp(3.0, 8.0));
    c.add_sized(TAMARISK, [0.5, 1.3], 0.14 * live * sun * h.brine * thicket * h.temperature.ramp(6.0, 11.0));
    // The shrubs of dry lands keep their distance, for each drinks the rain of all the ground around it. They live on what the winter stores deep
    // down, where grasses take the rain of summer. Frost leaves only the silver ones, and sand that the wind drives buries all but those in its hollows.
    let dry = live * sun * h.brush * h.moisture.ramp(1.1, 0.5) * h.temperature.ramp(1.0, 5.0) * (0.3 + 0.7 * h.wintry) * (0.45 + 0.55 * patch.ramp(0.30, 0.60))
        * h.affinity([(DESERT, 1.0), (STEPPE, 1.0), (MAQUIS, 0.6), (SAVANNA, 0.5)]) * (1.0 - 0.85 * h.loose.ramp(0.5, 1.0) * h.hollow.ramp(0.35, -0.05));
    let frost = h.coldest.ramp(8.0, 1.0);
    let tall = 0.55 + 0.45 * h.brush;
    c.add_grown(SAGEBRUSH, tall, dry * (0.42 + 0.43 * frost));
    c.add_scaled(DESERT_SCRUB, [0.70, 1.70], tall, 0.40 * dry * (1.0 - frost));
    c.add(YUCCA, h.america.pick(0.035 * dry * h.coldest.ramp(-4.0, 0.0), W::ZERO));
    let shallows = h.dry_land * band(h.clearance, [-0.65, 0.29], [-0.20, 0.08]);
    let reeds = shallows * h.temperature.ramp(1.0, 7.0) * h.slope.ramp(0.80, 0.35) * h.moisture.ramp(0.30, 0.82);
    c.add(BULRUSH, h.clumped(reeds * 3.0 * (1.0 - 0.25 * shade), REED_BEDS));
}

fn ground_cover(h: &Spots, c: &mut Choices, free: W, shade: W) {
    let suitable = free * h.slope.ramp(1.04, 0.48);
    let live = suitable * h.temperature.ramp(SNOWLINE - 1.0, SNOWLINE + 1.5) * (1.0 - h.snow);
    let sun = shade.ramp(0.55, 0.10);
    let wet = h.moisture.ramp(0.31, 0.94);
    let desert = h.biome(DESERT);
    let sand = h.sandy();
    let meadow = live * sun * h.moisture.ramp(0.17, 0.64) * (1.0 - desert * h.moisture.ramp(0.91, 0.32)) * (1.0 - 0.8 * swept(h));
    let bedside = h.noise(BEDSIDE);
    let tuft = bedside.ramp(0.31, 0.73);
    let steppe = h.affinity([(STEPPE, 1.0), (SAVANNA, 0.9), (TUNDRA, 0.45), (MAQUIS, 0.4), (TAIGA, 0.2)]);
    c.add(STEPPE_TUSSOCK, live * sun * tuft * ((0.94 - wet * 0.52) * steppe * h.moisture.ramp(0.14, 0.28)
        + 0.5 * desert * h.brush * (1.0 - 0.5 * h.wintry) * (1.0 - sand)));
    rank_tussocks(h, c, free, shade, bedside, [0.35, 0.75]);
    c.add(LUSH_GRASS, meadow * (0.12 + 0.43 * tuft) * (1.0 - 0.81 * (steppe + 0.24 * desert)));
    let flowers = 0.35 + 0.35 * h.affinity([(TUNDRA, 1.0), (MAQUIS, 1.0), (STEPPE, 0.8), (LAUREL, 0.6)]);
    c.add(WILDFLOWERS, h.clumped(meadow * wet * flowers * 0.56, MEADOWS));
    let field = meadow * wet * h.affinity([(BROADLEAF, 1.0), (MIXED, 0.7), (STEPPE, 0.5)])
        * h.slope.ramp(0.47, 0.24) * h.clearance.ramp(0.3, 0.9) * shade.ramp(0.40, 0.18);
    if field.gt(0.0).any() {
        let drift = h.clumped(h.clumped(field * h.grove.ramp(0.82, 0.27), MEADOWS), BLOOMS);
        let gold = h.spring();
        c.add(BUTTERCUP, drift * gold * 1.65);
        c.add(POPPY, drift * (1.0 - gold) * 0.5 * h.poppies);
    }

    let floor = live * shade.ramp(0.20, 0.65);
    c.add(WILD_GINGER, floor * tropics(h) * wet * (0.17 + 0.71 * tuft));
    c.add(WOOD_FERN, h.clumped(floor * wet * (1.0 - desert) * (0.62 + h.hollow * 0.37 + 0.5 * h.biome(MIXED)), FERNS));
    c.add(FALLEN_BOUGH, h.clumped(floor * 0.054, DEADFALL));
    let herb = floor * wet * h.slope.ramp(0.42, 0.14) * (1.0 - desert);
    c.add(WOOD_SORREL, h.clumped(herb * (0.56 - 0.39 * tuft), RUNNERS));
    // Turf closes over the stones of a slope that it holds.
    let scree = h.noise(SCREE).ramp(0.32, 0.78) * (1.0 - 0.95 * h.rooted);
    let apron = h.slope.ramp(0.27, 0.76) * (0.26 + 0.55 * h.exposure) + 0.10 * (h.biome(TUNDRA) * h.slope.ramp(0.06, 0.20) + desert);
    c.add(TALUS, (1.0 - sand) * suitable * scree * apron * (1.0 - h.winter()));
    c.add(TALUS, h.till * h.slope.ramp(1.04, 0.48) * (0.25 + 0.55 * scree));
    // Wind has left a few worn pebbles on the grit.
    c.add_sized(RIVER_COBBLES, [0.06, 0.20], sand * h.pan * suitable * 0.12);
    let margin = band(h.clearance, [-0.21, 0.58], [-0.04, 0.12]);
    c.add(RIVER_COBBLES, h.clumped(h.dry_land * margin * 0.60, COBBLE_BARS));
    let sedge = band(h.clearance, [-0.055, 1.32], [0.14, 0.48]) * h.dry_land * h.temperature.ramp(-3.0, 1.0) * h.slope.ramp(0.65, 0.20) * (1.0 - 0.55 * shade);
    c.add(TUFTED_SEDGE, sedge * 1.20 * bedside.ramp(0.29, 0.63));
}
