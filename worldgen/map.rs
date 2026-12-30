//! The Earth as a whole: how it lies on the sheet, its measured relief, and its climates, biomes and rocks, at 8 km to a pixel.
use super::earth::{self, finer::{Finer, Sight}, layers::Layers, rivers::{self, Rivers}, sheet::{self, Sheet}};
use super::{amplify::detail, climate::Climate, noise, relief::{self, dunes}, shapes::{self, Shape}, spatial::{Bounds, Points}, stream::Stream, tile::{self, Id, Tile}};
use crate::catalog::layout::{HALO, MAP, PIXEL, ROOT, S};
use crate::catalog::{biome, par, simd::W as Wide};
use std::array::from_fn;
use std::sync::{Arc, RwLock};

pub mod patch;

pub const AREA: usize = MAP * MAP;

/// Its files stay mapped to the end.
pub struct Map {
    pub sheet: Sheet,
    layers: Layers,
    finer: Finer,
    /// Ground that people shape. It alone may change while the engine runs.
    shapes: RwLock<Vec<Arc<Shape>>>,
    /// The places of which most is known.
    pub sights: Vec<Sight>,
    rivers: Rivers,
    pub climate: Climate,
    /// The biome of each pixel in the low four bits, and the rock under it in the high ones.
    pub land: &'static [u8],
    /// How high great rivers flood the ground of dry lands, then how high salt lies in their basins, in quarters of a metre, or `NONE`.
    pub plains: &'static [i16],
    /// What rivers, lakes and seas carry: what `carriedAt` in water.slang decodes, in blocks of BC5.
    pub waters: &'static [u8],
}

/// Where neither floods nor salt reach.
pub const NONE: f32 = -32768.0;

pub fn open(root: &str) -> std::io::Result<Map> {
    let ((maps, layers), (sheet, finer)) = par::join(|| (par::map(3, |k| earth::map(root, [earth::CLIMATE, earth::PLAINS, earth::WATERS][k])), Layers::open(root)), || (sheet::read(root), Finer::open(&format!("{root}/source/earth/fine"))));
    let (maps, layers, sheet, finer) = (maps.into_iter().collect::<std::io::Result<Vec<_>>>()?, layers?, sheet?, finer?);
    let [bytes, plains, waters] = maps[..].try_into().unwrap();
    let [trees, rain, land, sand, summer, winter, snow, frost] = from_fn(|k| &bytes[k * AREA..][..AREA]);
    let m = Map {
        sheet, rivers: rivers::open(&layers)?, sights: finer.sights(), layers, finer, land, shapes: Default::default(),
        plains: crate::catalog::file::typed(plains), waters,
        climate: Climate { trees, rain, sand, summer, winter, snow, frost, hues: &bytes[8 * AREA..] },
    };
    m.reshape(root)?;
    Ok(m)
}

/// What more has been measured of a tile: for its children, evened, and how far it counts out of 255; and as `Tile::known`, how far
/// that or something coarser does.
#[derive(Default)]
pub struct Survey { pub uncut: Vec<i32>, pub ground: Vec<i32>, pub share: Vec<u8>, pub known: Vec<u8>, pub cap: Vec<u8>, pub etch: Vec<i32> }

impl Map {
    /// Reads anew what people shaped, and tells where that has changed. If the list makes no sense all stays as it is.
    pub fn reshape(&self, root: &str) -> std::io::Result<Vec<Bounds>> {
        let old = self.shapes.read().unwrap().clone();
        let new = shapes::read(&std::fs::read_to_string(format!("{root}/earth/shapes.txt"))?, &self.layers, &self.sheet, &old)?;
        // Overlapping shapes also change the ground when their order changes.
        let mut changed = Vec::new();
        for (a, b) in [(&old, &new), (&new, &old)] {
            for (i, s) in a.iter().enumerate() {
                if !b.get(i).is_some_and(|other| Arc::ptr_eq(s, other)) { changed.push(s.bounds) }
            }
        }
        *self.shapes.write().unwrap() = new;
        Ok(changed)
    }

    /// What has been measured of a tile: its ground and the water on it, which is empty where there is none.
    pub fn measured(&self, id: Id, above: &[i32]) -> [Vec<i32>; 2] {
        let (mut ground, water) = self.layers.read(id, above);
        if id.level == rivers::LEVEL { let sand = dunes::ashore(id, self, &ground, &water); dunes::even(&mut ground, &sand) }
        [ground, water]
    }

    /// The streams on a tile down to `rivers::LEVEL` and those that come near it. Ice buries them.
    pub fn streams(&self, id: Id) -> Vec<Stream> {
        let mut streams = self.rivers.within(id);
        let buried = self.buried();
        streams.retain(|s| !buried(s.a, s.b));
        streams
    }

    /// Whether ice lies over water between two places.
    pub fn buried(&self) -> impl Fn([f64; 2], [f64; 2]) -> bool {
        let glaciers = self.finer.glaciers();
        let iced = move |at| {
            if let Some(d) = glaciers.inside(at) { return d > 0.0 }
            let t = texel(at[0], at[1]);
            let ice = |k: usize| (self.land[t.first + k] & 15 == biome::ICE) as u8 as f32;
            noise::bilerp(ice(0), ice(1), ice(MAP), ice(MAP + 1), t.u, t.v) > 0.5
        };
        move |a, b| iced(a) && iced(b)
    }

    /// Gives way to what more has been measured of a tile, evened out where it lies under `sand`.
    pub fn refine(&self, id: Id, parent: &Tile, sand: &[f32], original: &[i32], height: &mut [i32]) -> Survey {
        let mut s = Survey::default();
        if !parent.known.is_empty() { s.known = tile::halved(&parent.known, id) }
        if parent.uncut.is_empty() { return s }
        let shapes: Vec<_> = self.shapes.read().unwrap().iter().filter(|s| s.meets(id)).cloned().collect();
        let Some(uncut) = self.finer.finer(id, &parent.uncut).or_else(|| (!shapes.is_empty()).then(|| tile::subdivide(&parent.uncut, id, relief::W))) else { return s };
        s.ground = uncut.clone();
        dunes::rest(&mut s.ground, sand, id.cell() as f32);
        s.uncut = uncut;
        let mut shaped = if shapes.is_empty() { Vec::new() } else { vec![0.0; relief::W * relief::W] };
        let mut cap = Vec::new();
        for shape in &shapes { shape.lay(id, &mut s.ground, &mut shaped, &mut cap) }
        if !cap.is_empty() { s.cap = relief::crop(&cap) }
        let mut ground = relief::crop(&s.ground);
        let shaped = relief::crop(&shaped);
        detail::beds(parent, id, self, &shaped, &mut ground);
        if !shaped.is_empty() && !original.is_empty() {
            s.etch = detail::weather(parent, id, self, &s.ground, &shaped, height, original);
            for (z, d) in ground.iter_mut().zip(&s.etch) { *z += d }
        }
        s.share = self.finer.blend(id, HALO, &ground, height);
        if !shaped.is_empty() {
            s.share.resize(S * S, 0);
            for (((z, &ground), share), &own) in height.iter_mut().zip(&ground).zip(&mut s.share).zip(&shaped) {
                *z += ((ground - *z) as f32 * own).round() as i32;
                *share = (*share).max((255.0 * own) as u8);
            }
        }
        if s.known.is_empty() { s.known = s.share.clone() } else { for (known, &share) in s.known.iter_mut().zip(&s.share) { *known = share.max(*known) } }
        s
    }

    /// The biome at a point.
    pub fn name(&self, x: f64, y: f64) -> &'static str { biome::NAMES[(self.land[pixel(x, y)] & 15) as usize] }
}

/// Pixels east and north of the map's south-west corner.
#[inline(always)]
pub fn pixels(x: f64, y: f64) -> [f64; 2] { [(x + 0.5 * ROOT) / PIXEL, (y + 0.5 * ROOT) / PIXEL] }
#[inline(always)]
pub fn pixel(x: f64, y: f64) -> usize { let [column, row] = pixels(x, y).map(|p| noise::whole(p.floor().clamp(0.0, (MAP - 1) as f64))); row * MAP + column }

/// The first of four samples around a point, and the fractions towards the others.
#[derive(Clone, Copy)]
pub struct Texel { pub first: usize, pub u: f32, pub v: f32 }

#[inline(always)]
pub fn texel(x: f64, y: f64) -> Texel {
    let [across, up] = pixels(x, y).map(|p| (p - 0.5).clamp(0.0, MAP as f64 - 1.001));
    let (left, bottom) = (across.floor(), up.floor());
    Texel { first: noise::whole(bottom) * MAP + noise::whole(left), u: (across - left) as f32, v: (up - bottom) as f32 }
}

/// `Texel` at eight points.
#[derive(Clone, Copy)]
pub struct Texels { pub first: [usize; 8], pub u: Wide, pub v: Wide }

pub fn texels(at: &Points) -> Texels {
    let t: [Texel; 8] = from_fn(|k| texel(at.x[k], at.y[k]));
    Texels { first: t.map(|t| t.first), u: Wide::each(|k| t[k].u), v: Wide::each(|k| t[k].v) }
}
