//! Lays out text and panels as the quads the overlay pass draws.
use crate::catalog::{math::m32, passes::Quad};
use crate::font::{Font, Size};

#[derive(Clone, Copy)]
pub enum Align { Left, Centre, Right }

/// An sRGB colour as `0xRRGGBB` and its opacity.
pub fn rgba(hex: u32, alpha: f32) -> [f32; 4] {
    let linear = |shift: u32| {
        let v = (hex >> shift & 255) as f32 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { m32::pow((v + 0.055) / 1.055, 2.4) }
    };
    [linear(16), linear(8), linear(0), alpha]
}

/// Collects one frame's quads. Lengths are canvas units from the top left.
pub struct Canvas<'a> { pub font: &'a Font, pub size: [f32; 2], pub quads: Vec<Quad> }

pub fn new(font: &Font, extent: [u32; 2]) -> Canvas<'_> { Canvas { font, size: extent.map(|side| side as f32 / font.scale), quads: vec![] } }

impl Canvas<'_> {
    /// A box of `[left, top, width, height]`.
    pub fn fill(&mut self, area: [f32; 4], radius: f32, colour: [f32; 4]) { self.outline(area, radius, 0.0, colour) }

    pub fn outline(&mut self, [left, top, width, height]: [f32; 4], radius: f32, stroke: f32, colour: [f32; 4]) {
        let s = self.font.scale;
        let (low, high) = ([left * s, top * s], [(left + width) * s, (top + height) * s]);
        self.quads.push(Quad { low, high, colour, radius: radius * s, stroke: stroke * s, ..Default::default() });
    }

    /// The width of `text` with `spacing` ems between letters.
    pub fn width(&self, size: Size, spacing: f32, text: &str) -> f32 {
        let advances = text.chars().fold(0.0, |sum, letter| sum + self.font.cell(size, letter).advance);
        advances / self.font.scale + spacing * size.em() * text.chars().count().saturating_sub(1) as f32
    }

    /// Writes a line whose capitals centre on `x`, `y`.
    pub fn text(&mut self, x: f32, y: f32, size: Size, align: Align, colour: [f32; 4], text: &str) { self.spaced(x, y, size, align, 0.0, colour, text) }

    pub fn spaced(&mut self, x: f32, y: f32, size: Size, align: Align, spacing: f32, colour: [f32; 4], text: &str) {
        let s = self.font.scale;
        let left = match align {
            Align::Left => x,
            Align::Centre => x - 0.5 * self.width(size, spacing, text),
            Align::Right => x - self.width(size, spacing, text),
        };
        let mut pen = left * s;
        // A capital is seven tenths of an em tall.
        let baseline = ((y + 0.35 * size.em()) * s).round();
        for letter in text.chars() {
            let c = self.font.cell(size, letter);
            if c.side[0] > 0.0 {
                let low = [pen.round() + c.low[0], baseline + c.low[1]];
                let high = [low[0] + c.side[0], low[1] + c.side[1]];
                self.quads.push(Quad { low, high, uv_low: c.uv_low, uv_high: c.uv_high, colour, radius: -1.0, ..Default::default() });
            }
            pen += c.advance + spacing * size.em() * s;
        }
    }

    /// Darkens the surroundings of all drawn since quad `first`, so that it reads over any picture.
    pub fn halo(&mut self, first: usize) {
        let written = self.quads.split_off(first);
        for offset in [[-1.5, 0.0], [1.5, 0.0], [0.0, -1.5], [0.0, 1.5], [1.2, 1.2], [0.0, 3.0]] {
            let [x, y] = offset.map(|by: f32| by * self.font.scale);
            self.quads.extend(written.iter().map(|q| Quad {
                low: [q.low[0] + x, q.low[1] + y], high: [q.high[0] + x, q.high[1] + y], colour: rgba(0x05080b, 0.4 * q.colour[3]), ..*q
            }));
        }
        self.quads.extend(written);
    }
}
