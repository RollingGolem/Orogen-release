//! A contact sheet of every species, drawn without the GPU: `orogen sheet PREFIX [VARIANT...]`.
use crate::assets::{mesh::Part, packing, seeds, store::Model};
use crate::catalog::{joints, layout::{FLAG_NEEDLES, FLAG_ROCK}, math::m32, par, records::Cluster, simd::{V, v3}, species};
use crate::picture::Picture;

const PANEL: usize = 320;
const COLUMNS: usize = 6;
const WIDTH: usize = COLUMNS * PANEL;
const HEIGHT: usize = species::COUNT.div_ceil(COLUMNS) * PANEL;
/// Pixels to a radian at which the cut through each model is taken.
const PIXELS: f32 = 1440.0 / 1.092_605;
const SKY: V = v3(0.42, 0.56, 0.78);

/// Writes one picture for each of these variants.
pub fn draw(models: &[Model], prefix: &str, variants: &[usize]) -> std::io::Result<()> {
    for variant in variants {
        let panels = par::map(species::COUNT, |id| Panel::render(&models[id * species::VARIANTS + variant]));
        let rgba = (0..WIDTH * HEIGHT).map(|k| {
            let (x, y) = (k % WIDTH, k / WIDTH);
            let c = panels.get(y / PANEL * COLUMNS + x / PANEL).map_or(V::ZERO, |p| p[y % PANEL * PANEL + x % PANEL]);
            let [r, g, b] = c.xyz().map(|v| (m32::pow(v.clamp(0.0, 1.0), 1.0 / 2.2) * 255.0).round() as u8);
            [r, g, b, 255]
        }).collect();
        Picture { width: WIDTH, height: HEIGHT, rgba, ..Default::default() }.save(&format!("{prefix}{variant}.png"))?;
    }
    Ok(())
}

/// A square view, `side` metres across.
struct Panel { side: f32, scale: f32, colour: Vec<V>, depth: Vec<f32> }

impl Panel {
    fn render(m: &Model) -> Vec<V> {
        let grown = seeds::grow(m);
        let m = &grown.model(m);
        let side = (m.variant.sphere[3] * 2.15).max(1.25);
        let mut p = Panel { side, scale: PANEL as f32 / side, colour: vec![SKY; PANEL * PANEL], depth: vec![f32::MAX; PANEL * PANEL] };
        m.cut(v3(0.0, -3.0 * side, 0.45), PIXELS, |c| if packing::triangle_count(c) > 0 { p.mesh(m, c) } else { p.brick(m, c) });
        p.colour
    }

    fn mesh(&mut self, m: &Model, c: &Cluster) {
        let v = m.variant;
        for t in &m.triangles[c.triangles as usize / 3..][..packing::triangle_count(c)] {
            // Conifers stand without their snow, which the part of rock is.
            if v.flags & FLAG_NEEDLES != 0 && packing::corner_part(m.corners[c.first as usize + t[0] as usize]) == Part::Rock as u32 { continue }
            let corners = t.map(|k| {
                let corner = m.corners[c.first as usize + k as usize];
                let part = packing::corner_part(corner);
                let albedo = if part == Part::Rock as u32 { V::from(v.colours[0]) * 0.62 } else { V::from(v.colours[part.min(2) as usize]) };
                let leafy = (part == Part::Leaf as u32 || part == Part::Shoot as u32) as u32 as f32;
                let lit = shade(packing::corner_normal(corner), albedo, leafy, packing::corner_light(corner), v.flags);
                (self.project(packing::corner_position(corner, v.cube)), lit)
            });
            self.triangle(corners.map(|c| c.0), corners.map(|c| c.1));
        }
    }

    fn brick(&mut self, m: &Model, c: &Cluster) {
        let v = m.variant;
        let [x, y, z, size] = c.bounds;
        let pixels = size * self.scale;
        let area = pixels.min(1.0) * pixels.min(1.0);
        for i in c.first..c.first + packing::element_count(c) as u32 {
            let voxel = m.voxels[i as usize];
            let mut s = packing::voxel_shade(voxel);
            let snow = if v.flags & FLAG_NEEDLES != 0 { std::mem::take(&mut s.shoot) } else { 0.0 };
            // Short of whole wood, their bark is the load at which the snow falls.
            if v.flags & FLAG_NEEDLES != 0 && s.bark < 1.0 { s.bark = 0.0 }
            if threshold(i) >= packing::voxel_coverage(voxel) * (1.0 - snow) * area { continue }
            let [bark, leaf, shoot] = v.colours.map(V::from);
            let albedo = bark * s.bark + shoot * s.shoot + leaf * (1.0 - s.bark - s.shoot).max(0.0);
            let at = self.project(v3(x, y, z) + packing::voxel_centre(voxel) * size);
            let half = (pixels * 0.5).max(0.5);
            let lit = shade(packing::voxel_normal(voxel), albedo, 1.0 - s.bark, s.light, v.flags);
            self.each(at - V::splat(half), at + V::splat(half), |_, _| Some((at.z(), lit)));
        }
    }

    /// Pixels right and down, and the distance.
    fn project(&self, at: V) -> V {
        let ((sin, cos), [x, y, z]) = (m32::sin_cos(0.22), at.xyz());
        v3((x + self.side * 0.5) * self.scale, (self.side * 0.88 - y * sin - z * cos) * self.scale, y * cos - z * sin)
    }

    /// Draws the depth and the colour that `at` gives for the middle of each pixel between two corners.
    fn each(&mut self, low: V, high: V, at: impl Fn(f32, f32) -> Option<(f32, V)>) {
        // The first and one past the last pixel whose centre lies in an interval, within the panel.
        let span = |low: f32, high: f32| [(low - 0.5).ceil(), (high - 0.5).floor() + 1.0].map(|k| k.clamp(0.0, PANEL as f32) as usize);
        let ([left, right], [top, bottom]) = (span(low.x(), high.x()), span(low.y(), high.y()));
        for y in top..bottom {
            for x in left..right {
                let i = y * PANEL + x;
                if let Some((depth, colour)) = at(x as f32 + 0.5, y as f32 + 0.5) && depth < self.depth[i] { (self.depth[i], self.colour[i]) = (depth, colour) }
            }
        }
    }

    fn triangle(&mut self, at: [V; 3], lit: [V; 3]) {
        let edge = |p: V, q: V, x: f32, y: f32| (q.x() - p.x()) * (y - p.y()) - (q.y() - p.y()) * (x - p.x());
        let [a, b, c] = at;
        let area = edge(a, b, c.x(), c.y());
        if area.abs() < 1e-6 { return }
        self.each(a.min(b).min(c), a.max(b).max(c), |x, y| {
            let [u, v, w] = [edge(b, c, x, y), edge(c, a, x, y), edge(a, b, x, y)].map(|e| e / area);
            (u >= 0.0 && v >= 0.0 && w >= 0.0).then(|| (u * a.z() + v * b.z() + w * c.z(), lit[0] * u + lit[1] * v + lit[2] * w))
        });
    }
}

fn threshold(index: u32) -> f32 { joints::hash(index.wrapping_mul(0x9E37_79B1)) as f32 / u32::MAX as f32 }

fn shade(normal: V, albedo: V, leafy: f32, light: f32, flags: u32) -> V {
    let sun = v3(-0.66, -0.55, 0.5).normalize();
    if flags & FLAG_ROCK != 0 {
        let n = if normal.length_squared() > 0.0 { normal.normalize() } else { V::Z };
        return albedo * ((n.dot(sun).max(0.0) * 0.95 + 0.22 * (0.5 + 0.5 * n.z())) * (0.35 + 0.65 * light));
    }
    let sunward = normal.dot(sun);
    let through = 0.5 * leafy;
    let [front, back] = [0.6, -0.6].map(|k| (0.4 + k * sunward).clamp(0.0, 1.0));
    let scattered = 0.118 * (1.0 + through) * (1.0 - normal.length_squared());
    albedo * ((front * front + through * back * back + scattered) * light * light.sqrt() + 0.18 * (0.6 + 0.4 * normal.z()) * light.sqrt())
}
