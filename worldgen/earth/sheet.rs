//! The Earth's flat sheet, and where each of its places lies on the globe.
//!
//! Both are complex planes: w is a place on the sheet, east of its middle and north of it in metres, and z the stereographic place on the
//! globe about the first axis of the frame. Between the two runs a power series for each patch.
use super::load;
use crate::catalog::file::typed;
use crate::catalog::layout::{PLANET, ROOT};
use crate::catalog::math::m64;
use crate::catalog::simd::{D, d3};
use std::array::from_fn;
use std::f64::consts::PI;

/// Patches to a side, each the size of a tile at level 8.
const GRID: usize = 256;
pub const SIDE: f64 = ROOT / 256.0;
const TERMS: usize = 17;
const NONE: u32 = u32::MAX;

/// A complex number.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct Z { pub re: f64, pub im: f64 }

pub const ZERO: Z = z(0.0, 0.0);
const ONE: Z = z(1.0, 0.0);
#[inline(always)]
const fn z(re: f64, im: f64) -> Z { Z { re, im } }

impl Z {
    #[inline(always)] pub fn plus(self, b: Z) -> Z { z(self.re + b.re, self.im + b.im) }
    #[inline(always)] pub fn minus(self, b: Z) -> Z { z(self.re - b.re, self.im - b.im) }
    #[inline(always)] pub fn times(self, b: Z) -> Z { z(self.re * b.re - self.im * b.im, self.re * b.im + self.im * b.re) }
    #[inline(always)] pub fn scaled(self, by: f64) -> Z { z(self.re * by, self.im * by) }
    #[inline(always)] pub fn conjugate(self) -> Z { z(self.re, -self.im) }
    #[inline(always)] pub fn squared(self) -> f64 { self.re * self.re + self.im * self.im }
    #[inline(always)] pub fn over(self, b: Z) -> Z { self.times(b.conjugate()).scaled(1.0 / b.squared()) }
    #[inline(always)] fn single(self) -> [f32; 2] { [self.re as f32, self.im as f32] }
}

#[derive(Clone, Copy)]
pub struct Sheet {
    /// Unit vectors from the Earth's centre: the middle of the z plane, and its two axes.
    frame: [D; 3],
    /// The series of each patch, or `NONE` where only open sea lies.
    slots: &'static [u32],
    /// Where the middle of each square degree lies, from the north-west.
    degrees: &'static [Z],
    series: &'static [[Z; TERMS]],
}

pub fn read(root: &str) -> std::io::Result<Sheet> {
    let bytes = super::open(root, "sheet")?;
    let (slots, rest) = bytes[80..].split_at(4 * GRID * GRID);
    let (degrees, series) = rest.split_at(16 * 180 * 360);
    let frame = from_fn(|k| { let [x, y, z] = load(bytes, 24 * k); d3(x, y, z) });
    Ok(Sheet { frame, slots: typed(slots), degrees: typed(degrees), series: typed(&series[..16 * TERMS * load::<u64>(bytes, 72) as usize]) })
}

/// A patch and a place on it, both from -1 to 1 across it.
#[derive(Clone, Copy)]
struct Spot { slot: u32, at: Z }

/// A place on the globe and how the sheet lies on it there.
#[derive(Clone, Copy, Debug)]
pub struct Place {
    pub z: Z,
    /// Unit vectors from the Earth's centre: straight up, and along the sheet's two axes.
    pub up: D,
    pub right: D,
    pub ahead: D,
    /// Metres of the ground to a metre of the sheet.
    pub scale: f64,
    /// dz/dw over its length: turns the sheet's axes into those of z.
    pub turn: Z,
}

/// Radians north and east of a way from the Earth's centre.
pub fn angles(up: D) -> [f64; 2] { let [x, y, z] = up.xyz(); [m64::atan2(z, m64::hypot(x, y)), m64::atan2(y, x)] }
fn degrees(up: D) -> [f64; 2] { angles(up).map(|a| a * (180.0 / PI)) }

/// The unit vector from the Earth's centre to a latitude and longitude in degrees.
pub fn zenith(latitude: f64, longitude: f64) -> D {
    let ((sin, cos), (sine, cosine)) = (m64::sin_cos(latitude * (PI / 180.0)), m64::sin_cos(longitude * (PI / 180.0)));
    d3(cos * cosine, cos * sine, sin)
}

impl Place {
    pub fn latitude(&self) -> f64 { degrees(self.up)[0] }
    pub fn longitude(&self) -> f64 { degrees(self.up)[1] }
    /// The way north on the sheet, a unit vector. At the poles it points along the sheet's second axis.
    pub fn north(&self) -> [f64; 2] {
        let (x, y) = (self.right.z(), self.ahead.z());
        let length = m64::hypot(x, y);
        if length < 1e-9 { [0.0, 1.0] } else { [x / length, y / length] }
    }
}

impl Sheet {
    #[inline]
    fn spot(&self, w: Z) -> Spot {
        let (x, y) = (w.re / SIDE + 128.0, w.im / SIDE + 128.0);
        let (column, row) = (x.floor().clamp(0.0, 255.0), y.floor().clamp(0.0, 255.0));
        Spot { slot: self.slots[row as usize * GRID + column as usize], at: z(2.0 * (x - column) - 1.0, 2.0 * (y - row) - 1.0) }
    }

    /// The value and slope of a patch's series.
    #[inline]
    fn follow(&self, p: Spot) -> (Z, Z) {
        let [terms @ .., last] = &self.series[p.slot as usize];
        let (value, slope) = terms.iter().rev().fold((*last, ZERO), |(value, slope), &term| (value.times(p.at).plus(term), slope.times(p.at).plus(value)));
        (value, slope.scaled(2.0 / SIDE))
    }

    /// Whether the sheet reaches a place.
    pub fn holds(&self, x: f64, y: f64) -> bool { x.abs().max(y.abs()) < ROOT / 2.0 && self.spot(z(x, y)).slot != NONE }

    /// Whether the sheet has no patch anywhere in a square about a point.
    pub fn bare(&self, x: f64, y: f64, side: f64) -> bool {
        let [column, row] = [x, y].map(|p| (if side < SIDE { p / SIDE + 128.0 } else { (p - 0.5 * side) / SIDE + 128.5 }).floor() as usize);
        let across = (side / SIDE).max(1.0) as usize;
        self.slots.chunks_exact(GRID).skip(row).take(across).all(|slots| slots[column..column + across].iter().all(|&s| s == NONE))
    }

    /// The unit vector of a place in the z plane.
    pub fn up(&self, z: Z) -> D {
        let q = z.squared();
        (self.frame[0] * (1.0 - q) + self.frame[1] * (2.0 * z.re) + self.frame[2] * (2.0 * z.im)) * (1.0 / (1.0 + q))
    }

    /// The place under a point of the sheet. Beyond the sheet it is that of the nearest patch along a row or a column.
    pub fn at(&self, x: f64, y: f64) -> Place {
        let mut p = self.spot(z(x, y));
        if p.slot == NONE {
            let around = (1..128).flat_map(|step| [-1.0, 1.0].map(|way| way * step as f64 * SIDE)).flat_map(|far| [z(x + far, y), z(x, y + far)]);
            p = around.map(|w| self.spot(w)).find(|q| q.slot != NONE).unwrap_or(Spot { slot: 0, ..p });
        }
        let (z, slope) = self.follow(p);
        self.stand(z, slope)
    }

    fn stand(&self, z: Z, slope: Z) -> Place {
        let (q, x, y) = (z.squared(), z.re, z.im);
        // The tangents of the globe along the axes of z.
        let part = 1.0 / (1.0 + q);
        let along = (self.frame[1] * (1.0 + q - 2.0 * x * x) - self.frame[2] * (2.0 * x * y) - self.frame[0] * (2.0 * x)) * part;
        let across = (self.frame[2] * (1.0 + q - 2.0 * y * y) - self.frame[1] * (2.0 * x * y) - self.frame[0] * (2.0 * y)) * part;
        let length = slope.squared().sqrt();
        let turn = slope.scaled(1.0 / length);
        let (right, ahead) = (along * turn.re + across * turn.im, across * turn.re - along * turn.im);
        Place { z, up: self.up(z), right, ahead, scale: length * 2.0 * PLANET * part, turn }
    }

    /// Where a unit vector from the Earth's centre meets the sheet.
    pub fn under(&self, up: D) -> [f64; 2] {
        let [north, east] = degrees(up);
        let (row, column) = ((90.0 - north).clamp(0.0, 179.0) as usize, (east + 180.0).clamp(0.0, 359.0) as usize);
        let part = 1.0 / (1.0 + up.dot(self.frame[0])).max(1e-12);
        let z = z(up.dot(self.frame[1]) * part, up.dot(self.frame[2]) * part);
        let first = self.settle(z, self.degrees[row * 360 + column]);
        if self.meets(first, z) { return first }
        // The middle of the square degree may lie across a tear.
        let around = (0..9).map(|k| self.settle(z, self.degrees[(row + k / 3).clamp(1, 180) * 360 - 360 + (column + k % 3 + 359) % 360]));
        { around }.find(|&at| self.meets(at, z)).unwrap_or(first)
    }

    /// Whether the sheet has a stereographic place at a point.
    fn meets(&self, at: [f64; 2], place: Z) -> bool { self.holds(at[0], at[1]) && self.follow(self.spot(z(at[0], at[1]))).0.minus(place).squared() < 1e-20 }

    /// Where a place of the globe lies, looked for from a point of the sheet near it.
    pub fn settle(&self, z: Z, near: Z) -> [f64; 2] {
        let mut w = near;
        for _ in 0..8 {
            let p = self.spot(w);
            if p.slot == NONE { break }
            let (value, slope) = self.follow(p);
            let step = z.minus(value).over(slope);
            w = w.plus(step);
            if step.squared() < 1e-14 { break }
        }
        [w.re, w.im]
    }

    /// Where a latitude and longitude in degrees lie on the sheet.
    pub fn place(&self, latitude: f64, longitude: f64) -> [f64; 2] { self.under(zenith(latitude, longitude)) }

    /// The bend of a square `side` metres wide.
    pub fn bend(&self, x: f64, y: f64, side: f64) -> Bend {
        let p = self.spot(z(x, y));
        if p.slot == NONE { return Bend { terms: [ZERO; BENDS], error: f32::INFINITY } }
        // Moves the series to the middle of the square, a synthetic division for each term.
        let mut terms = self.series[p.slot as usize];
        for k in 0..BENDS { for n in (k..TERMS - 1).rev() { terms[n] = terms[n].plus(terms[n + 1].times(p.at)) } }
        let mut by = 1.0;
        let mut out = Bend { terms: from_fn(|k| { let term = terms[k].scaled(by); by *= side / SIDE; term }), error: 0.0 };
        let edge = [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0), (0.0, -1.0), (0.0, 1.0), (-1.0, 0.0), (1.0, 0.0)];
        let error = edge.iter().fold(0.0f64, |error, (u, v)| {
            let q = self.spot(z(x + 0.49999 * u * side, y + 0.49999 * v * side));
            if q.slot == NONE { error } else { error.max(self.follow(q).0.minus(out.at(z(0.99998 * u, 0.99998 * v))).squared()) }
        });
        out.error = (error.sqrt() * 2.0 * PLANET / (1.0 + terms[0].squared())) as f32;
        out
    }
}

/// Coefficients of a bend.
pub const BENDS: usize = 6;

/// How a square of the sheet lies on the globe: z as a polynomial of the place on it, from -1 to 1 across.
#[derive(Clone, Copy)]
pub struct Bend {
    pub terms: [Z; BENDS],
    /// Metres by which it strays, or infinity where the sheet does not reach its middle.
    pub error: f32,
}

impl Bend {
    #[inline]
    pub fn at(&self, at: Z) -> Z { self.terms.iter().rev().copied().reduce(|value, term| value.times(at).plus(term)).unwrap() }

    /// The bend as the eye sees it: metres from the point under it, stereographic, along the sheet's axes there.
    fn beside(&self, eye: &Place) -> [Z; BENDS] {
        let (ahead, away) = (eye.turn.conjugate().scaled(2.0 * PLANET), eye.z.conjugate());
        let inverse = ONE.over(ONE.plus(away.times(self.terms[0])));
        let mut out = [ZERO; BENDS];
        for k in 0..BENDS {
            let sum = ahead.times(if k == 0 { self.terms[0].minus(eye.z) } else { self.terms[k] });
            out[k] = (1..=k).fold(sum, |sum, j| sum.minus(away.times(self.terms[j]).times(out[k - j]))).times(inverse);
        }
        out
    }

    pub fn seen(&self, eye: &Place) -> [[f32; 2]; BENDS] { self.beside(eye).map(Z::single) }

    /// The same as the first three powers of metres of the sheet from the south-west corner of a square `side` metres wide.
    pub fn footing(&self, eye: &Place, side: f64) -> [[f32; 2]; 3] {
        let (c, by) = (self.beside(eye), 2.0 / side);
        // The corner lies at -1 on both axes.
        let s = z(1.0, 1.0);
        let square = s.times(s);
        let first = c[0].minus(c[1].times(s)).plus(c[2].times(square)).minus(c[3].times(square).times(s));
        let second = c[1].minus(c[2].times(s).scaled(2.0)).plus(c[3].times(square).scaled(3.0)).scaled(by);
        let third = c[2].minus(c[3].times(s).scaled(3.0)).scaled(by * by);
        [first, second, third].map(Z::single)
    }
}
