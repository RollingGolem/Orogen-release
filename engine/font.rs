//! The interface face, read from its TrueType file and rasterised for one window size.
use crate::catalog::{math::m32, par};
use std::array::from_fn;

#[derive(Clone, Copy)]
pub enum Size { Small, Body, Title }
const SIZES: [Size; 3] = [Size::Small, Size::Body, Size::Title];

impl Size {
    /// Canvas units to the em.
    #[inline]
    pub fn em(self) -> f32 { [17.0, 22.0, 68.0][self as usize] }
}

/// Pixel metrics of a glyph from the pen on the baseline, and its place in the atlas.
#[derive(Clone, Copy, Default)]
pub struct Cell { pub advance: f32, pub low: [f32; 2], pub side: [f32; 2], pub uv_low: [f32; 2], pub uv_high: [f32; 2] }

/// ASCII, Latin-1, then the marks of `MARKS`.
const LETTERS: usize = 95 + 95 + MARKS.len();
const MARKS: [u32; 7] = [0x2013, 0x2014, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022];
pub const WIDTH: usize = 2048;
/// The shortest and narrowest layout, in canvas units.
const LEAST: [f32; 2] = [1100.0, 1080.0];

#[derive(Default)]
pub struct Font {
    /// Pixels to the canvas unit.
    pub scale: f32,
    cells: Vec<Cell>,
    /// Coverage, `WIDTH` texels a row.
    pub atlas: Vec<u8>,
}

/// Pixels to the canvas unit in a window, in steps so that resizing seldom rebuilds the atlas.
pub fn scale(extent: [u32; 2]) -> f32 {
    let fit = (extent[0] as f32 / LEAST[0]).min(extent[1] as f32 / LEAST[1]);
    ((fit * 16.0).floor() / 16.0).max(0.5)
}

type Point = [f32; 2];
type Line = [Point; 2];

/// The parts of the file that hold the outlines.
struct Face<'a> {
    bytes: &'a [u8],
    cmap: usize,
    glyf: usize,
    hmtx: usize,
    loca: usize,
    /// Glyphs with an advance of their own.
    advances: usize,
    units: f32,
    /// Glyph offsets take four bytes.
    long: bool,
}

impl Face<'_> {
    fn new(bytes: &[u8]) -> Face<'_> {
        let mut f = Face { bytes, cmap: 0, glyf: 0, hmtx: 0, loca: 0, advances: 0, units: 0.0, long: false };
        let table = |tag: &[u8]| (12..).step_by(16).take(f.word(4)).find(|at| bytes[*at..].starts_with(tag)).map_or(0, |at| f.long(at + 8));
        let [cmap, head, hhea, glyf, hmtx, loca] = [b"cmap", b"head", b"hhea", b"glyf", b"hmtx", b"loca"].map(|tag| table(tag));
        let map = (0..f.word(cmap + 2)).map(|k| cmap + f.long(cmap + 8 + 8 * k)).filter(|at| f.word(*at) == 4).last().unwrap_or(0);
        let (advances, units, long) = (f.word(hhea + 34), f.word(head + 18) as f32, f.word(head + 50) != 0);
        f = Face { bytes, cmap: map, glyf, hmtx, loca, advances, units, long };
        f
    }

    #[inline(always)]
    fn word(&self, at: usize) -> usize { u16::from_be_bytes([self.bytes[at], self.bytes[at + 1]]) as usize }
    #[inline(always)]
    fn short(&self, at: usize) -> i32 { self.word(at) as i16 as i32 }
    #[inline(always)]
    fn long(&self, at: usize) -> usize { self.word(at) << 16 | self.word(at + 2) }

    /// The glyph of a character in the segments of a format 4 map.
    fn glyph(&self, code: usize) -> usize {
        let (size, ends) = (self.word(self.cmap + 6), self.cmap + 14);
        let Some(end) = (ends..ends + size).step_by(2).find(|end| self.word(*end) >= code) else { return 0 };
        let start = end + size + 2;
        if self.word(start) > code { return 0 }
        let (delta, range) = (self.word(start + size), start + 2 * size);
        let glyph = match self.word(range) { 0 => code, offset => self.word(range + offset + 2 * (code - self.word(start))) };
        if glyph == 0 { 0 } else { glyph + delta & 0xFFFF }
    }

    /// Adds a glyph's outline, scaled by `scale` and moved by `x`, `y` font units.
    fn outline(&self, glyph: usize, scale: f32, x: f32, y: f32, lines: &mut Vec<Line>) {
        let b = self.bytes;
        let [at, end] = [glyph, glyph + 1].map(|k| if self.long { self.long(self.loca + 4 * k) } else { 2 * self.word(self.loca + 2 * k) });
        if at == end { return }
        let contours = self.short(self.glyf + at);
        let mut p = self.glyf + at + 10;
        // Accented letters are made of others, each moved but not turned.
        while contours < 0 {
            let (flags, part) = (self.word(p), self.word(p + 2));
            let [dx, dy] = if flags & 1 != 0 { [self.short(p + 4), self.short(p + 6)] } else { [b[p + 4], b[p + 5]].map(|d| d as i8 as i32) };
            self.outline(part, scale, x + dx as f32, y + dy as f32, lines);
            p += if flags & 1 != 0 { 8 } else { 6 } + if flags & 8 != 0 { 2 } else if flags & 0x40 != 0 { 4 } else if flags & 0x80 != 0 { 8 } else { 0 };
            if flags & 0x20 == 0 { return }
        }
        let ends = p;
        p += 2 * contours as usize;
        let count = self.word(p - 2) + 1;
        p += 2 + self.word(p);
        let mut flags: Vec<u8> = Vec::with_capacity(count);
        while flags.len() < count {
            let more = if b[p] & 8 != 0 { b[p + 1] as usize } else { 0 };
            flags.resize(flags.len() + 1 + more, b[p]);
            p += 1 + (b[p] >> 3 & 1) as usize;
        }
        let mut points: Vec<Point> = vec![[0.0; 2]; count];
        for axis in 0..2 {
            let mut v = 0;
            for (point, flag) in points.iter_mut().zip(&flags) {
                let (small, same) = (flag >> (1 + axis) & 1 != 0, flag >> (4 + axis) & 1 != 0);
                if small {
                    v += if same { b[p] as i32 } else { -(b[p] as i32) };
                    p += 1;
                } else if !same {
                    v += self.short(p);
                    p += 2;
                }
                point[axis] = if axis == 0 { (v as f32 + x) * scale } else { -(v as f32 + y) * scale };
            }
        }
        let mut first = 0;
        for c in 0..contours as usize {
            let last = self.word(ends + 2 * c);
            let on = |k: usize| flags[k] & 1 != 0;
            // A curve's ends lie on the outline, or halfway between two control points.
            let start = if on(first) { points[first] } else if on(last) { points[last] } else { half(points[first], points[last]) };
            let mut pen = start;
            for k in first..=last {
                let next = if k == last { first } else { k + 1 };
                let from = pen;
                if on(k) {
                    pen = points[k];
                    lines.push([from, pen]);
                } else {
                    pen = if on(next) { points[next] } else { half(points[k], points[next]) };
                    curve(from, points[k], pen, lines);
                }
            }
            lines.push([pen, start]);
            first = last + 1;
        }
    }

    /// A glyph's metrics, before it has a place in the atlas, and its coverage.
    fn draw(&self, code: u32, pixels: f32) -> (Cell, Vec<u8>) {
        let glyph = self.glyph(code as usize);
        let mut c = Cell { advance: self.word(self.hmtx + 4 * glyph.min(self.advances - 1)) as f32 * pixels, ..Default::default() };
        let mut lines = Vec::new();
        self.outline(glyph, pixels, 0.0, 0.0, &mut lines);
        if lines.is_empty() { return (c, vec![]) }
        let ends = |axis: usize| lines.iter().map(move |l| l[0][axis]);
        c.low = from_fn(|axis| ends(axis).fold(f32::MAX, f32::min).floor());
        c.side = from_fn(|axis| ends(axis).fold(f32::MIN, f32::max).ceil() - c.low[axis]);
        let [width, height] = c.side.map(|side| side as usize);
        let mut area = vec![0.0; (width + 2) * height];
        for l in &lines { cover(&mut area, width + 2, l.map(|p| from_fn(|axis| p[axis] - c.low[axis]))) }
        let row = |row: &[f32]| {
            let mut sum = 0.0;
            row[..width].iter().map(|a| { sum += a; (sum.abs() * 255.0).round().min(255.0) as u8 }).collect::<Vec<_>>()
        };
        (c, area.chunks_exact(width + 2).flat_map(row).collect())
    }
}

#[inline(always)]
fn half(a: Point, b: Point) -> Point { [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5] }

/// Cuts a quadratic curve into lines that stray less than a tenth of a pixel from it.
fn curve(a: Point, b: Point, c: Point, lines: &mut Vec<Line>) {
    let bend = m32::hypot(a[0] - 2.0 * b[0] + c[0], a[1] - 2.0 * b[1] + c[1]);
    let steps = (bend / 0.4).sqrt().ceil().max(1.0);
    let mut from = a;
    for k in 1..=steps as usize {
        let t = k as f32 / steps;
        let s = 1.0 - t;
        let to = from_fn(|axis| s * s * a[axis] + 2.0 * s * t * b[axis] + t * t * c[axis]);
        lines.push([from, to]);
        from = to;
    }
}

/// Adds the signed area to the right of a line to each pixel it crosses, `width` pixels a row. A running sum along the row then gives coverage.
fn cover(area: &mut [f32], width: usize, [from, to]: Line) {
    if from[1] == to[1] { return }
    let (sign, [x0, y0], [x1, y1]) = if from[1] < to[1] { (1.0, from, to) } else { (-1.0, to, from) };
    let slope = (x1 - x0) / (y1 - y0);
    for (row, area) in area.chunks_exact_mut(width).enumerate().take(y1.ceil() as usize).skip(y0 as usize) {
        let (top, bottom) = (y0.max(row as f32), y1.min(row as f32 + 1.0));
        let tall = bottom - top;
        if tall <= 0.0 { continue }
        let (a, b) = (x0 + (top - y0) * slope, x0 + (bottom - y0) * slope);
        let (low, high) = (a.min(b), a.max(b));
        // Split the line where it crosses columns.
        for column in low as usize..=high as usize {
            let left = column as f32;
            let (from, to) = (low.max(left), high.min(left + 1.0));
            let share = if high > low { (to - from) / (high - low) } else { 1.0 };
            if share <= 0.0 && high > low { continue }
            let d = sign * tall * share;
            let inside = 1.0 - ((from + to) * 0.5 - left);
            area[column] += d * inside;
            area[column + 1] += d * (1.0 - inside);
        }
    }
}

pub fn new(file: &[u8], scale: f32) -> Font {
    let f = Face::new(file);
    let letters: Vec<u32> = (32..127).chain(0xA1..0x100).chain(MARKS).collect();
    let drawn = par::map(3 * LETTERS, |k| f.draw(letters[k % LETTERS], SIZES[k / LETTERS].em() * scale / f.units));
    let (mut cells, mut atlas) = (Vec::with_capacity(drawn.len()), Vec::new());
    let (mut x, mut y, mut shelf) = (0, 0, 0);
    for (mut c, coverage) in drawn {
        if !coverage.is_empty() {
            let [width, height] = c.side.map(|side| side as usize);
            if x + width + 1 > WIDTH { (x, y, shelf) = (0, y + shelf + 1, 0) }
            shelf = shelf.max(height);
            atlas.resize(atlas.len().max((y + shelf + 1) * WIDTH), 0);
            for (row, texels) in coverage.chunks_exact(width).enumerate() { atlas[(y + row) * WIDTH + x..][..width].copy_from_slice(texels) }
            c.uv_low = [x as f32, y as f32];
            x += width + 1;
        }
        cells.push(c);
    }
    let size = [WIDTH as f32, (atlas.len() / WIDTH) as f32];
    for c in &mut cells {
        c.uv_high = from_fn(|axis| (c.uv_low[axis] + c.side[axis]) / size[axis]);
        c.uv_low = from_fn(|axis| c.uv_low[axis] / size[axis]);
    }
    Font { scale, cells, atlas }
}

impl Font {
    #[inline]
    pub fn cell(&self, size: Size, letter: char) -> Cell {
        let index = match letter as u32 {
            code @ 32..127 => code as usize - 32,
            code @ 0xA1..0x100 => code as usize - 0xA1 + 95,
            code => MARKS.iter().position(|mark| *mark == code).map_or(31, |k| 190 + k),
        };
        self.cells[LETTERS * size as usize + index]
    }

    /// Texel rows of the atlas.
    pub fn rows(&self) -> usize { self.atlas.len() / WIDTH }
}
