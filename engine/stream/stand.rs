//! How squares of the sheet stand on the globe, and what the eye sees of them.
use crate::camera::Eye;
use crate::catalog::{layout::{LOWEST_GROUND, PLANET}, math::m64::acos, simd::*};
use crate::worldgen::earth::sheet::{self, Bend, Place, Sheet, Z};

/// A square of the sheet: how it bends, and the box that holds its ground in the frame of its middle.
pub struct Stand {
    pub bend: Bend,
    pub place: Place,
    /// Half-widths of the box in metres, and how far its edge falls below its middle.
    wide: [f64; 2],
    sag: f64,
    /// The angle at the Earth's centre from the middle to the farthest of it.
    reach: f64,
    /// Whether the sheet has nothing anywhere in it.
    pub bare: bool,
}

impl Stand {
    /// The square `side` metres wide about a point of the sheet.
    pub fn new(s: &Sheet, x: f64, y: f64, side: f64) -> Stand {
        let mut out = Stand { bend: s.bend(x, y, side), place: s.at(x, y), wide: [0.0; 2], sag: 0.0, reach: 0.0, bare: s.bare(x, y, side) };
        // A square wider than a patch of the sheet does not follow the bend of its middle.
        let broad = side > sheet::SIDE;
        let steps = if broad { 4 } else { 2 };
        for k in 0..(steps + 1) * (steps + 1) {
            let [re, im] = [k % (steps + 1), k / (steps + 1)].map(|n| 2.0 * n as f64 / steps as f64 - 1.0);
            let up = if broad { s.at(x + 0.5 * side * re, y + 0.5 * side * im).up } else { s.up(out.bend.at(Z { re, im })) };
            let e = out.turned(up);
            out.wide = [out.wide[0].max(e.x().abs() * PLANET), out.wide[1].max(e.y().abs() * PLANET)];
            out.sag = out.sag.max((1.0 - e.z()) * PLANET);
            out.reach = out.reach.max(acos(e.z().clamp(-1.0, 1.0)));
        }
        if broad {
            // Half a step and more may lie between a sample and what it stands for.
            let gap = side / steps as f64;
            out.wide = out.wide.map(|w| w + gap);
            out.sag += gap;
            out.reach += gap / PLANET;
        }
        out
    }

    /// A direction of the Earth's axes along the sheet's at the middle, and up.
    #[inline(always)]
    pub fn turned(&self, v: D) -> D { d3(v.dot(self.place.right), v.dot(self.place.ahead), v.dot(self.place.up)) }
}

/// The eye in the Earth's axes, and all that a view takes in.
pub struct Watcher {
    up: D,
    /// Metres from the Earth's centre.
    at: D,
    /// Inward normals of the frustum's planes, and how far the eye lies inside each.
    planes: [(D, f64); 5],
    /// The angles at the Earth's centre from the eye to its horizon over the sea, and over the lowest ground.
    horizon: [f64; 2],
}

/// The angle at the Earth's centre between what stands so high and the farthest ground of a level that is in sight of it.
fn dip(height: f64, level: f64) -> f64 { acos((PLANET + level) / (PLANET + height.max(level))) }

/// A square as the eye has it before it.
pub struct Seen {
    /// Metres to the nearest that the square can hold.
    pub distance: f64,
    /// The sine of the steepest angle under which it is seen.
    pub steep: f64,
    to: D,
}

impl Watcher {
    pub fn new(eye: &Eye) -> Watcher {
        let (p, z) = (&eye.place, eye.position.z());
        let planes = eye.planes().map(|q| { let n = D::from(q); (p.right * n.x() + p.ahead * n.y() + p.up * n.z(), n.lane(3)) });
        Watcher { up: p.up, at: p.up * (PLANET + z), planes, horizon: [dip(z, 0.0), dip(z, LOWEST_GROUND)] }
    }

    /// The angle at the Earth's centre past which the globe hides all ground between two elevations.
    pub fn horizon(&self, bottom: f64, top: f64) -> f64 {
        // The sea hides nothing from an eye below its level, or of ground that lies there.
        let [sea, lowest] = self.horizon;
        if sea == 0.0 || bottom < 0.0 { lowest + dip(top, LOWEST_GROUND) } else { sea + dip(top, 0.0) }
    }

    /// The square with its ground between two elevations, unless it lies past their `horizon`.
    #[inline]
    pub fn sees(&self, s: &Stand, bottom: f64, top: f64, horizon: f64) -> Option<Seen> {
        if acos(self.up.dot(s.place.up).clamp(-1.0, 1.0)) - s.reach > horizon { return None }
        let to = s.place.up * PLANET - self.at;
        let [x, y, z] = (D::ZERO - s.turned(to)).xyz();
        let low = bottom - s.sag;
        let out = [(x.abs() - s.wide[0]).max(0.0), (y.abs() - s.wide[1]).max(0.0), (low - z).max(z - top).max(0.0)];
        let distance = (out[0] * out[0] + out[1] * out[1] + out[2] * out[2]).sqrt();
        Some(Seen { distance, steep: (z - low).abs().max((z - top).abs()) / distance.max(1e-3), to })
    }

    /// Whether some of the square may lie in view.
    #[inline]
    pub fn shows(&self, s: &Stand, seen: &Seen, bottom: f64, top: f64) -> bool {
        let (middle, half) = (0.5 * (bottom - s.sag + top), 0.5 * (top - bottom + s.sag));
        self.planes.iter().all(|&(plane, inside)| {
            let [x, y, z] = s.turned(plane).xyz();
            plane.dot(seen.to) + z * middle + (x.abs() * s.wide[0] + y.abs() * s.wide[1] + z.abs() * half) + inside >= 0.0
        })
    }
}
