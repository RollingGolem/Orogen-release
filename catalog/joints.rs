//! The joints that split bedrock into blocks, and the beds of layered rock. Cliffs, ledges and terrain stand on them, and
//! `engine/shaders/joints.slang` mirrors them for faces, stains and moss.
use super::{layout::{CLOSED, EARLY, HEAPED, PANEL, RISER, STRAY}, simd::D};
use std::arch::x86_64::*;
use std::f64::consts::TAU;

/// Three sets of joints. Each counts its planes along a gradient: the shorter that is, the wider apart they lie.
struct Frame {
    sets: [[f64; 3]; 3],
    axes: [[f64; 3]; 3],
    volume: f64,
    /// Square lengths of the gradients.
    squares: [f64; 3],
}

const fn frame(sets: [[f64; 3]; 3]) -> Frame {
    let axes = [cross(sets[1], sets[2]), cross(sets[2], sets[0]), cross(sets[0], sets[1])];
    Frame { sets, axes, volume: dot(sets[0], axes[0]), squares: [dot(sets[0], sets[0]), dot(sets[1], sets[1]), dot(sets[2], sets[2])] }
}

/// Two steep sets, then the sheeting. A younger set stops at the older ones. In 1/32 steps every set repeats within the shader's origin wrap.
static MASSIVE: Frame = frame([[30.0 / 32.0, -11.0 / 32.0, 6.0 / 32.0], [13.0 / 32.0, 15.0 / 32.0, -3.0 / 32.0], [-10.0 / 32.0, 8.0 / 32.0, 24.0 / 32.0]]);
/// In layered rock level beds take the place of the sheeting. They are the oldest, and the steep sets stand upright on them.
static LAYERED: Frame = frame([[30.0 / 32.0, -11.0 / 32.0, 0.0], [13.0 / 32.0, 15.0 / 32.0, 0.0], [0.0, 0.0, 1.0]]);
const TURN: f64 = TAU / 32768.0;

#[inline(always)]
pub fn hash(value: u32) -> u32 {
    let x = (value ^ value >> 16).wrapping_mul(0x7feb_352d);
    let x = (x ^ x >> 15).wrapping_mul(0x846c_a68b);
    x ^ x >> 16
}
/// The low bits of a seed, in [0, 1).
#[inline(always)]
pub fn unit16(seed: u32) -> f32 { (seed & 65535) as f32 / 65536.0 }
/// One of a block's own samples, in [0, 1).
#[inline(always)]
pub fn roll(id: u32, k: u32) -> f32 { unit16(hash(id ^ k)) }

#[inline(always)]
const fn dot(a: [f64; 3], b: [f64; 3]) -> f64 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }
const fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] { [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]] }
#[inline(always)]
fn ease(t: f32) -> f32 { t * t * (3.0 - 2.0 * t) }
#[inline(always)]
fn unit(t: f32) -> f32 { t.max(0.0).min(1.0) }

/// Sines of four numbers below 2^26.
#[inline(always)]
fn sine(x: D) -> D {
    let y = x * 0.636_619_772_367_581_4;
    unsafe {
        let half = _mm256_blendv_pd(_mm256_set1_pd(0.5), _mm256_set1_pd(-0.5), _mm256_cmp_pd::<_CMP_LT_OQ>(y.0, D::ZERO.0));
        let q = D(_mm256_round_pd::<{ _MM_FROUND_TO_ZERO | _MM_FROUND_NO_EXC }>(_mm256_add_pd(y.0, half)));
        let r = (((x - q * 1.570_796_325_802_803) - q * 9.920_935_739_593_517e-10) - q * 5.721_188_709_663_575e-18) - q * 1.644_625_693_632_425_8e-26;
        // The quarter turn, off the mantissa of a larger number.
        let turn = _mm256_castpd_si256((q + D::all(6_755_399_441_055_744.0)).0);
        let z = r * r;
        let series = |of: [f64; 7]| of.into_iter().rev().map(D::all).reduce(|sum, c| c - z * sum).unwrap();
        let s = r * (D::all(1.0) - z * series([0.16666666666666666, 0.008333333333333333, 0.0001984126984126984, 0.0000027557319223985893,
            0.00000002505210838544172, 1.6059043836821613e-10, 7.647163731819817e-13]));
        let c = D::all(1.0) - z * (D::all(0.5) - z * series([0.041666666666666664, 0.001388888888888889, 0.0000248015873015873, 0.0000002755731922398589,
            0.00000000208767569878681, 1.1470745597729725e-11, 4.779477332387385e-14]));
        let sign = _mm256_slli_epi64::<62>(_mm256_and_si256(turn, _mm256_set1_epi64x(2)));
        D(_mm256_xor_pd(_mm256_blendv_pd(s.0, c.0, _mm256_castsi256_pd(_mm256_slli_epi64::<63>(turn))), _mm256_castsi256_pd(sign)))
    }
}
/// Of eight.
#[inline(always)]
fn sines(x: [f64; 8]) -> [f64; 8] {
    let ([a, b, c, d], [e, f, g, h]) = (sine(D::load(&x)).array(), sine(D::load(&x[4..])).array());
    [a, b, c, d, e, f, g, h]
}

/// Shares of jointed and of upright rock in a wall of quiet slabs. The great joints of either steep set run through a
/// whole wall, and the rock beside each has closed up into blocks or parted into pillars.
pub fn kinds(p: [f64; 3]) -> [f32; 2] { stray(p, false).kinds() }

/// The great joint of a set at a whole number of steps along it.
#[inline(always)]
fn great(near: f64, k: u32) -> u32 { hash((near as i64 & 7) as u32 ^ (81 + k) << 8) }

#[derive(Clone, Copy, Default)]
pub struct Block {
    pub id: u32,
    pub centre: [f64; 3],
    /// Metres to the nearest joint of each set, negative where it lies against the gradient.
    pub gap: [f32; 3],
    /// Its bed, the metres that this is thick and how far up it the point lies.
    bed: u32,
    thick: f32,
    phase: f32,
}

/// A point that has wandered with the joints around it, and how far the blocks beside the great ones reach there.
#[derive(Clone, Copy)]
pub struct Stray { pub at: [f64; 3], swell: f32 }

impl Stray {
    pub fn kinds(&self) -> [f32; 2] {
        let mut share = [0.0f32; 2];
        for k in 0..2 {
            let (here, upright) = self.beside(k);
            share[upright as usize] = share[upright as usize].max(here);
        }
        share
    }

    /// How much of the rock has changed beside the great joints of a set, and whether into pillars.
    #[inline(always)]
    fn beside(&self, k: usize) -> (f32, bool) {
        let u = dot(MASSIVE.sets[k], self.at) / PANEL;
        let near = (u + 0.5).floor();
        let id = great(near, k as u32);
        let apart = (u - near - 0.5 * (unit16(id) as f64 - 0.5)).abs() * PANEL / MASSIVE.squares[k].sqrt();
        let wide = (4.0 + 27.0 * roll(id, 1)) * self.swell;
        (ease(unit((wide - apart as f32) / 12.0 + 0.5)), roll(id, 2) < 0.3)
    }
}

/// Joints wander, so that no edge is ruled. They are planes to a point moved by this. In `layered` rock its height counts metres up a pile of
/// beds, which a gentle dip carries on for kilometres.
pub fn stray(p: [f64; 3], layered: bool) -> Stray {
    let [x, y, z] = p;
    // Three slow waves, then three quick ones.
    let t = [TURN * (271.0 * y + 162.0 * z), TURN * (245.0 * z + 146.0 * x), TURN * (287.0 * x - 177.0 * y),
        TURN * (1617.0 * z - 887.0 * y), TURN * (1408.0 * x + 991.0 * z), TURN * (1721.0 * y + 730.0 * x)];
    let bend = sines([2.0 * t[0], 2.0 * t[1], 2.0 * t[2], 2.0 * t[3], 2.0 * t[4], 2.0 * t[5], TURN * (311.0 * x - 203.0 * y + 477.0 * z), 0.0]);
    let wave = sines([t[0] + 1.3 * bend[0], t[1] + 1.3 * bend[1], t[2] + 1.3 * bend[2],
        t[3] + bend[3], t[4] + bend[4], t[5] + bend[5], TURN * (x + 2.0 * y), TURN * (3.0 * y - 5.0 * x)]);
    let mut off = [1.2 * wave[0] + 0.2 * wave[3], 1.2 * wave[1] + 0.2 * wave[4], 1.2 * wave[2] + 0.2 * wave[5]];
    if layered { off[2] = 0.3 * off[2] + 24.0 * wave[6] + 5.0 * wave[7] }
    Stray { at: [x + off[0], y + off[1], z + off[2]], swell: (0.62 + 0.38 * bend[6]) as f32 }
}

#[inline(always)]
fn seed(i: i64, mask: i64, id: u32) -> u32 { hash((i & mask) as u32 ^ id) }
#[inline(always)]
fn joint(i: i64, seed: u32) -> f64 { i as f64 + STRAY * (unit16(seed) as f64 - 0.5) }
#[inline(always)]
fn closed(i: i64, seed: u32, size: f64) -> bool { size < PANEL && i & 1 == 0 && seed >> 16 < CLOSED }
#[inline(always)]
fn wrap(size: f64) -> i64 { (1024.0 / size) as i64 - 1 }

/// The block around a point that has wandered. `size` is a power of two up to 128 metres.
pub fn block(p: [f64; 3], size: f64, layered: bool) -> Block {
    // The oldest set comes first. Beds never repeat.
    if layered { parted(p, size, &LAYERED, [2, 0, 1], 0xFFFF_FFFF) } else { parted(p, size, &MASSIVE, [0, 1, 2], wrap(size)) }
}
/// The block between the greatest joints.
pub fn panel(p: [f64; 3]) -> Block { block(p, PANEL, false) }

#[inline(always)]
fn parted(p: [f64; 3], size: f64, frame: &Frame, order: [usize; 3], sheets: i64) -> Block {
    let mut b = Block { id: hash((size * 1024.0) as u32), ..Default::default() };
    for k in order {
        let mask = if k == 2 { sheets } else { wrap(size) };
        let u = dot(frame.sets[k], p) / size;
        // The joints on either side of the point: the one nearest to an even spacing, and the next one across the point.
        let near = (u + 0.5).floor() as i64;
        let near_seed = seed(near, mask, b.id);
        let ahead = u < joint(near, near_seed);
        let next = if ahead { near - 1 } else { near + 1 };
        let next_seed = seed(next, mask, b.id);
        let ((mut first, mut first_seed), (mut last, mut last_seed)) = if ahead { ((next, next_seed), (near, near_seed)) } else { ((near, near_seed), (next, next_seed)) };
        if closed(first, first_seed, size) {
            first -= 1;
            first_seed = seed(first, mask, b.id);
        } else if closed(last, last_seed, size) {
            last += 1;
            last_seed = seed(last, mask, b.id);
        }
        let (low, high) = (joint(first, first_seed), joint(last, last_seed));
        // A power of two scales the inverse exactly.
        let metres = size * (1.0 / frame.squares[k].sqrt());
        b.gap[k] = (if u - low < high - u { low - u } else { high - u } * metres) as f32;
        for axis in 0..3 { b.centre[axis] += 0.5 * (low + high) * size * frame.axes[k][axis] / frame.volume }
        b.id = first_seed.wrapping_add(b.id.rotate_left(9));
        if k == 2 { (b.bed, b.thick, b.phase) = (first_seed, ((high - low) * metres) as f32, ((u - low) / (high - low)) as f32) }
    }
    b
}

impl Block {
    /// A shelf on a sloping sheet of massive rock. The lip spans a cell on each side of the joint.
    pub fn sheet(&self, grade: [f32; 2], cell: f32) -> f32 {
        let opened = unit((roll(self.id, 4) - 0.37) / 0.43);
        if opened == 0.0 { return 0.0 }
        let [x, y, z] = MASSIVE.sets[2].map(|v| v as f32);
        let (dx, dy) = (x + z * grade[0], y + z * grade[1]);
        let span = cell * ((dx * dx + dy * dy) / MASSIVE.squares[2] as f32).sqrt();
        let cut = unit(self.gap[2].abs() / span.max(0.01));
        let shown = unit(1.6 - 2.5 * span / self.thick);
        (0.5 - self.phase) * self.thick.min(2.5 * cell) * ease(cut) * shown * opened
    }

    /// Soil lies no steeper than `hold`. Layered rock that climbs more steeply does so in steps: a gentler tread over each bed, up to a face
    /// that ends at the next one. Tells by how many metres that moves a place on a slope of this `grade`, and the grade that it then has. A
    /// second time hardly moves it.
    pub fn step(&self, grade: f32, hold: f32) -> (f32, f32) {
        if grade <= hold - EARLY || grade >= RISER { return (0.0, grade) }
        let shown = unit((grade - hold + EARLY) / 0.35);
        let hold = (hold + HEAPED * hold.min(1.0) * (grade - hold)).min(grade - 0.15);
        let tread = (RISER - grade) / (RISER - hold);
        // Hard beds stand out all along a steep slope. Where turf still holds a few of their blocks do, half sunk in it and some only in part. The soft
        // ones leave it to the thinner beds in them.
        let end = self.gap[0].abs().min(self.gap[1].abs()) / self.thick;
        let sunk = 0.6 * unit((end - 0.4 * roll(self.id, 72)) / 0.1);
        let whole = ease(unit((roll(self.bed, 70) - 0.3) / 0.4)) * unit((roll(self.id, 71) - 0.95 + 0.9 * shown) / 0.1) * (sunk + (1.0 - sunk) * shown);
        let (rise, slope) = if self.phase < tread { (self.phase * hold / grade, hold) } else { (1.0 - (1.0 - self.phase) * RISER / grade, RISER) };
        (whole * (rise - self.phase) * self.thick, grade + (slope - grade) * whole)
    }
}

/// How far a gully has cut into a wall along the steep joints of its greatest blocks.
pub fn gully(panel: &Block, normal: [f32; 3]) -> f32 {
    (0..2).fold(0.0, |most: f32, k| {
        let d = dot(MASSIVE.sets[k], normal.map(f64::from));
        let facing = ease(unit((1.0 - (d * d / MASSIVE.squares[k]) as f32 - 0.35) / 0.35));
        // Either wall of the joint has worn back by its own width, so that most stand as open corners.
        let r = roll(panel.id, 50 + k as u32);
        most.max(facing * (1.0 - panel.gap[k].abs() / (2.0 + 16.0 * (r * r))).max(0.0))
    })
}
