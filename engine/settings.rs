//! Preferences the menu changes, kept between sessions as `key value` lines.
use crate::{camera, options::defaults};
use std::{env, fs};

defaults! {
    Settings {
        /// Vertical field of view in radians.
        fov: f64 = camera::FOV,
        /// Multiplies the mouse's turn rate.
        sensitivity: f64 = 1.0,
        fullscreen: bool,
        /// Rows of pixels, or 0 for as many as the window has.
        rows: u32,
        /// How loud the world is, from 0 to 1.
        volume: f64 = 0.7,
        hud: bool = true,
    }
}

fn folder() -> String {
    env::var("XDG_CONFIG_HOME").or_else(|_| env::var("HOME").map(|home| home + "/.config")).map_or(".".into(), |config| config + "/orogen")
}

pub fn load() -> Settings {
    let mut s = Settings::default();
    for line in fs::read_to_string(folder() + "/settings").unwrap_or_default().lines() {
        let Some((name, Ok(v))) = line.split_once(' ').map(|(name, v)| (name, v.parse::<f64>())) else { continue };
        match name {
            _ if !v.is_finite() => {}
            "fov" => s.fov = v,
            "sensitivity" => s.sensitivity = v,
            "fullscreen" => s.fullscreen = v != 0.0,
            "rows" => s.rows = v as u32,
            "volume" => s.volume = v.clamp(0.0, 1.0),
            "hud" => s.hud = v != 0.0,
            _ => {}
        }
    }
    s
}

impl Settings {
    pub fn save(&self) {
        let text = format!("fov {}\nsensitivity {}\nfullscreen {}\nrows {}\nvolume {}\nhud {}\n", self.fov, self.sensitivity, self.fullscreen as u8, self.rows,
            self.volume, self.hud as u8);
        let folder = folder();
        if fs::create_dir_all(&folder).and_then(|_| fs::write(folder + "/settings", text)).is_err() { eprintln!("settings were not saved") }
    }
}
