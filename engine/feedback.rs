//! Reports of what looks wrong: a frame, the spot marked on it, a comment, and what it takes to debug it.
use crate::catalog::{layout::{MAX_LEVEL, PLANET}, passes::{self, Globals, TileInstance}, simd::{D, V, d3}, species::PROFILES};
use crate::{app::App, camera::Eye, controls::{Chart, Screen}, options, picture::{self, Picture}, screens::{coordinates, fixed, metres}, worldgen::tile};
use std::{fs, io::Result, process::Command};

/// Pixels a side of the cut around the mark.
const CUTOUT: usize = 640;

/// A surface in the picture.
#[derive(Default)]
pub struct Spot {
    pub name: String,
    /// What draws it, in brackets.
    source: String,
    /// The point of the sheet below and its metres above the sea. None in the sky.
    at: Option<D>,
    /// Metres from the eye. None on a map.
    away: Option<f64>,
}
impl Spot {
    fn new(name: &str, source: impl Into<String>) -> Self { Self { name: name.into(), source: source.into(), ..Default::default() } }
    /// How far off it is, to follow its name.
    pub fn distance(&self) -> String { self.away.map_or(String::new(), |d| format!(", {} away", metres(d))) }
}

/// A frame being reported.
#[derive(Default)]
pub struct Feedback {
    picture: Picture,
    /// What it was drawn from, and the uniforms.
    drawn: Option<(Eye, Globals)>,
    tiles: Vec<TileInstance>,
    /// The map's view, if the report is of the map.
    chart: Option<Chart>,
    /// Arguments that give the view, and the title bar.
    pose: String,
    title: String,
    /// The marked pixel, at first the middle of the view.
    pub mark: [f64; 2],
    pub spot: Spot,
    pub comment: String,
    /// Byte of the comment that the next letter goes before.
    pub caret: usize,
}

impl Feedback {
    pub fn insert(&mut self, text: &str) {
        self.comment.insert_str(self.caret, text);
        self.caret += text.len();
    }

    /// Deletes the letter or the word before the caret.
    pub fn erase(&mut self, word: bool) {
        let blank = [' ', '\n'];
        let from = if word { self.comment[..self.caret].trim_end_matches(blank).trim_end_matches(|c| !blank.contains(&c)).len() } else { self.beside(false) };
        self.comment.replace_range(from..self.caret, "");
        self.caret = from;
    }

    /// The place a letter on or back.
    pub fn beside(&self, ahead: bool) -> usize {
        let (before, after) = self.comment.split_at(self.caret);
        if ahead { self.caret + after.chars().next().map_or(0, char::len_utf8) } else { self.caret - before.chars().next_back().map_or(0, char::len_utf8) }
    }
}

/// The highest report in a folder.
fn newest(folder: &str) -> Result<u64> { Ok(fs::read_dir(folder)?.flatten().filter_map(|entry| entry.file_name().to_str()?.parse().ok()).max().unwrap_or(0)) }

impl App<'_> {
    /// Reports the frame just drawn.
    pub fn report(&mut self, eye: &Eye, g: &Globals) {
        self.controls.behind = self.controls.screen;
        self.show(Screen::Feedback);
        self.feedback = Feedback {
            picture: picture::capture(self.extent, true), drawn: Some((*eye, *g)), tiles: self.streamer.draws.tiles.clone(), chart: self.controls.open_chart(),
            pose: options::view(self), title: self.title.clone(), mark: self.extent.map(|side| (side / 2) as f64), ..Default::default()
        };
        self.identify();
    }

    /// Finds the surface at the mark.
    pub fn identify(&mut self) {
        let (f, p) = (&self.feedback, &self.feedback.picture);
        let (column, row) = ((f.mark[0] as usize).min(p.width - 1), (f.mark[1] as usize).min(p.height - 1));
        self.feedback.spot = if let Some(c) = f.chart {
            let mut spot = Spot::new("", " (the map)");
            if let Some(up) = c.pointed(f.mark, [p.width as u32, p.height as u32]) {
                let [x, y] = self.map.sheet.under(up);
                (spot.name, spot.at) = (self.named([x, y]).into(), Some(d3(x, y, self.streamer.ground(x, y))));
            }
            spot
        } else if let (index, Some((eye, g))) = (row * p.width + column, &f.drawn) && p.depth[index] != 0.0 {
            // As `viewRay` in prelude.slang.
            let [u, v] = [(column, 0), (row, 1)].map(|(at, axis)| (at as f32 + 0.5 - g.jitter[axis]) / g.screen[axis] * 2.0 - 1.0);
            let ray = D::from((V::from(g.forward) + V::from(g.right) * u - V::from(g.up) * v) * (passes::NEAR / p.depth[index]));
            let from = eye.place.right * ray.x() + eye.place.ahead * ray.y() + eye.place.up * (ray.z() + eye.position.z() + PLANET);
            let high = from.length();
            let [x, y] = self.map.sheet.under(from * (1.0 / high));
            let mut spot = Spot { at: Some(d3(x, y, high - PLANET)), away: Some(ray.length()), ..self.surface(p.visible[index]) };
            let [ground, water] = self.streamer.surface(x, y);
            if spot.name == "terrain" && water > ground { spot.name = "water".into() }
            spot
        } else { Spot::new("sky", "") };
    }

    /// Names what a visibility id draws, and where that comes from.
    fn surface(&self, [id, _]: [u32; 2]) -> Spot {
        let (kind, instance) = (id >> passes::KIND_SHIFT, id & (passes::ID_LOOSE - 1));
        if id & passes::ID_GRASS != 0 { return Spot::new("grass", "") }
        if kind == passes::KIND_TERRAIN {
            let Some(t) = self.feedback.tiles.get(instance as usize) else { return Spot::new("terrain", "") };
            let level = (t.place & (passes::TILE_OCEAN - 1)) >> passes::TILE_QUARTER_BITS;
            return Spot::new("terrain", format!(" (tile L{level} {},{})", t.tile[0], t.tile[1]));
        }
        if kind == passes::KIND_STONE && id & passes::ID_LOOSE != 0 { return Spot::new("gravel or moss", "") }
        let Some((at, p)) = self.streamer.planted(instance) else { return Spot::new("a plant or stone", "") };
        let name = PROFILES[tile::species_of(p) as usize].name.replace('_', " ");
        Spot::new(&name, format!(" ({} m tall, tile L{} {},{})", fixed(tile::height_of(p), 1), at.level, at.x, at.y))
    }

    /// Saves the open report and returns to what it was opened over. It stays open if that fails.
    pub fn file(&mut self) {
        match self.write_report() {
            Err(e) => return self.notify(&format!("Feedback was not saved: {e}")),
            Ok(number) => self.notify(&format!("Feedback {number} saved")),
        }
        self.show(self.controls.behind);
    }

    fn describe(&self, at: D) -> String {
        let [x, y, z] = at.xyz();
        let ([ground, water], finest) = (self.streamer.surface(x, y), self.streamer.under(x, y, MAX_LEVEL).id.level);
        let (place, name) = (coordinates(&self.map.sheet.at(x, y), 8), self.named([x, y]));
        let [x, y, z, ground, water] = [x, y, z, ground, water].map(|v| fixed(v, 2));
        format!("{place}, elevation {z} m; {name}; sheet {x}, {y}, ground {ground}, water {water}, finest tile L{finest}")
    }

    /// Writes a report to the next numbered folder in `feedback`, from where it moves to `done` once dealt with, and returns its number.
    fn write_report(&self) -> Result<u64> {
        let (f, folder, done) = (&self.feedback, format!("{}/feedback", self.root), format!("{}/feedback/done", self.root));
        fs::create_dir_all(&done)?;
        let number = 1 + newest(&folder)?.max(newest(&done)?);
        let folder = format!("{folder}/{number:03}");
        fs::create_dir(&folder)?;
        f.picture.save(&format!("{folder}/shot.png"))?;
        let (cut, [left, top]) = f.picture.around(f.mark, CUTOUT);
        cut.save(&format!("{folder}/mark.png"))?;
        fs::write(format!("{folder}/globals.txt"), f.drawn.as_ref().map_or(String::new(), |d| format!("{:?}\n", d.1)))?;

        let build = Command::new("git").args(["-C", &self.root, "describe", "--always", "--dirty"]).output().map(|ran| ran.stdout).unwrap_or_default();
        let [place, camera] = [f.spot.at, f.drawn.as_ref().map(|d| d.0.position)].map(|at| at.map_or("none".into(), |at| self.describe(at)));
        let ([x, y], Feedback { spot, pose, title, picture, comment, .. }) = (f.mark.map(|v| v as u64), f);
        let text = format!("# Feedback {number}

{}

- Pictures: `shot.png` is the {} as it was on screen. `mark.png` is cut from it at {left},{top}, at full size.
- Mark: pixel {x},{y} of {}×{}, on {}{}{}
- Marked point: {place}
- Camera: {camera}
- View: `{pose}`
- State: {title}
- Build: {}
- Shader globals: `globals.txt`
", match comment.trim() { "" => "(no comment)", text => text }, if f.chart.is_none() { "world" } else { "map" }, picture.width, picture.height, spot.name,
            spot.distance(), spot.source, String::from_utf8_lossy(&build).trim());
        fs::write(format!("{folder}/report.md"), text)?;
        Ok(number)
    }
}
