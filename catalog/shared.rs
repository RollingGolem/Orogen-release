//! What the shaders and the GPU layer in C are told about the engine: constants, record layouts and binding slots.
use super::species::{Form, PROFILES, VARIANTS, YOUNG};
use super::{biome, layout, passes, records, rock, tint};
use Slot::*;

#[derive(Clone, Copy)]
pub enum Slot { UniformBuffer, StorageBuffer, SampledImage, StorageImage, CombinedImageSampler, Structure }

/// Descriptor set 0. A binding's place is its index.
pub const BINDINGS: [(&str, Slot); passes::BINDINGS] = [
    ("GLOBALS", UniformBuffer), ("SCENE", SampledImage), ("DEPTH", CombinedImageSampler), ("VISIBLE", SampledImage), ("FRAME_DATA", StorageBuffer),
    ("SURFACE", StorageImage), ("LOOKS", StorageBuffer), ("AIR_OUT", StorageImage), ("CUMULI", CombinedImageSampler), ("CUMULI_OUT", StorageImage),
    ("TRANSMITTANCE", CombinedImageSampler), ("SCATTERED", CombinedImageSampler), ("SKYLIGHT", CombinedImageSampler),
    ("SKY_VIEW", CombinedImageSampler), ("AERIAL", CombinedImageSampler), ("WEATHER", CombinedImageSampler), ("CLOUDS", CombinedImageSampler),
    ("NOISE_OUT", StorageImage), ("NOISE", CombinedImageSampler), ("FOG_CEILING", CombinedImageSampler), ("HEIGHTS", SampledImage),
    ("TILES", StorageBuffer), ("DIRECTORY", StorageBuffer), ("SHADING", StorageImage), ("SHADE", CombinedImageSampler),
    ("CANOPY", CombinedImageSampler), ("GROUND", SampledImage), ("CLIMATE", CombinedImageSampler), ("FLOWS", SampledImage), ("BIOMES", SampledImage),
    ("VARIANTS", StorageBuffer), ("CLUSTERS", StorageBuffer), ("CORNERS", StorageBuffer), ("TRIANGLES", StorageBuffer), ("VOXELS", StorageBuffer),
    ("PLANTS", StorageBuffer), ("SLABS", StorageBuffer), ("CHUNKS", StorageBuffer), ("DRAWN", StorageBuffer), ("PAIRS", StorageBuffer),
    ("CHART", CombinedImageSampler), ("AERIAL_OUT", StorageImage), ("CLOUD_SHADOW", CombinedImageSampler), ("SUN_LEVELS", StorageBuffer),
    ("SUN_DEPTHS", CombinedImageSampler), ("MAT_COLOR", CombinedImageSampler), ("MAT_NORMAL", CombinedImageSampler),
    ("MAT_SURFACE", CombinedImageSampler), ("HISTORY", CombinedImageSampler), ("STABLE", CombinedImageSampler), ("BLOOM", CombinedImageSampler),
    ("HALO_BLUR", CombinedImageSampler), ("EXPOSURE", StorageBuffer), ("GRASS_DEPTH", CombinedImageSampler), ("SCAN_COLOR", CombinedImageSampler),
    ("SCAN_NORMAL", CombinedImageSampler), ("HORIZON", StorageImage), ("SCENE_OUT", StorageImage), ("PIXELS", StorageImage),
    ("COUNTS", StorageBuffer), ("RIPPLE_OUT", StorageImage), ("RIPPLE", CombinedImageSampler), ("EXTINCTION", StorageBuffer),
    ("RADIANCE_OUT", StorageImage), ("RADIANCE", CombinedImageSampler), ("IRRADIANCE_OUT", StorageImage), ("IRRADIANCE", CombinedImageSampler),
    ("SCAN_ROUGHNESS", CombinedImageSampler), ("DOME", CombinedImageSampler), ("DOME_OUT", StorageImage), ("GROUND_FOG", CombinedImageSampler),
    ("GROUND_FOG_OUT", StorageImage), ("FOG_DEPTH", CombinedImageSampler), ("FOG_DEPTH_OUT", StorageImage), ("QUADS", StorageBuffer),
    ("GLYPHS", CombinedImageSampler), ("VALLEY_OUT", StorageImage), ("VALLEY", CombinedImageSampler), ("SNOW_OUT", StorageImage),
    ("SNOW", CombinedImageSampler), ("CUMULUS", CombinedImageSampler), ("CIRRUS", CombinedImageSampler), ("VIEWS", CombinedImageSampler),
    ("LAST_SURFACE", SampledImage), ("COLOUR_OUT", StorageImage), ("LAST_COLOUR", SampledImage), ("TRACE_OUT", StorageImage),
    ("LAST_TRACE", SampledImage), ("SPLATS", StorageImage), ("SKYLINE", StorageImage), ("WORLD", Structure), ("RAY_MODELS", StorageBuffer),
    ("RAY_INSTANCES", StorageBuffer), ("RAY_FACES", StorageBuffer), ("CELLS", StorageBuffer), ("CELL_SUMS", StorageBuffer),
    ("SUN_RAYS_OUT", StorageImage), ("SUN_RAYS", SampledImage), ("PROBE_LIGHT_OUT", StorageImage), ("PROBE_LIGHT", CombinedImageSampler),
    ("SPANS_OUT", StorageImage), ("SPANS", CombinedImageSampler), ("KNOTS_OUT", StorageImage),
    ("COAST", StorageBuffer), ("DROPLETS", StorageBuffer), ("WAKE_FLOW", StorageImage), ("WAKE_OUT", StorageImage), ("WAKE", CombinedImageSampler),
    ("SPATTER", StorageImage), ("WET_OUT", StorageImage), ("WET", CombinedImageSampler), ("BEADS", StorageBuffer), ("LEAF_BENDS", StorageBuffer),
    ("SEA_MODES", StorageBuffer), ("SEA_OUT", StorageImage), ("SEA", CombinedImageSampler), ("SEA_LIFT_OUT", StorageImage),
    ("SEA_LIFT", CombinedImageSampler), ("CAUSTIC_SUM", StorageImage), ("CAUSTIC_OUT", StorageImage), ("CAUSTIC", CombinedImageSampler),
    ("TRACKS_OUT", StorageImage), ("TRACKS", CombinedImageSampler), ("MESH_HEIGHTS", StorageImage), ("SUN_HEIGHTS", CombinedImageSampler),
    ("FOAM_OUT", StorageImage), ("FOAM", CombinedImageSampler), ("CHART_PLACES", SampledImage), ("SNOWS", CombinedImageSampler),
    ("SEASONS", CombinedImageSampler), ("SHEET_SHADOW", CombinedImageSampler), ("STARS", SampledImage), ("GALAXY_OUT", StorageImage),
    ("GALAXY", CombinedImageSampler), ("HUES", CombinedImageSampler), ("CLOUDS_OUT", StorageImage), ("LAST_CLOUDS", CombinedImageSampler),
    ("CLOUD_NOTES_OUT", StorageImage), ("LAST_CLOUD_NOTES", CombinedImageSampler), ("CLOUD_RAYS_OUT", StorageImage), ("CLOUD_RAYS", SampledImage),
    ("CLOUD_AWAY_OUT", StorageImage), ("CLOUD_AWAY", SampledImage), ("CLOUD_NOTES", SampledImage), ("WATERS", CombinedImageSampler),
    ("SITE", StorageImage), ("RELIEF_OUT", StorageImage), ("RELIEF", CombinedImageSampler), ("RELIEF_KEYS", StorageImage),
    ("LADEN_VIEWS", CombinedImageSampler), ("PLACED", StorageBuffer), ("TONES_OUT", StorageImage), ("TONES", CombinedImageSampler),
];

/// Every constant that a shader or the GPU layer reads, by the name it is defined under.
pub fn defines() -> Vec<(String, String)> {
    let mut all = Vec::new();
    for (name, value) in layout::DEFINES.iter().chain(passes::DEFINES) {
        match format!("{value:?}") {
            list if list.starts_with('[') => for (i, v) in list[1..list.len() - 1].split(", ").enumerate() { all.push((format!("LAYOUT_{name}_{i}"), v.into())) },
            value => all.push((format!("LAYOUT_{name}"), value)),
        }
    }
    for (i, (name, _)) in BINDINGS.iter().enumerate() { all.push((format!("BIND_{name}"), i.to_string())) }
    let mut ids = |prefix: &str, names: &[&str], first: usize| for (i, name) in names.iter().enumerate() { all.push((format!("{prefix}_{name}"), format!("{}u", first + i))) };
    ids("BIOME", &biome::IDS, 0);
    ids("TINT", &tint::IDS, biome::COUNT);
    ids("ROCK", &rock::IDS, 0);
    ids("SPECIES", &PROFILES.map(|p| p.name), 0);
    let bedded: u32 = rock::BEDDED.iter().enumerate().map(|(id, on)| (*on as u32) << id).sum();
    let [a, b, c, d] = rock::ZONES;
    for (name, value) in [("VARIANTS", format!("{VARIANTS}u")), ("YOUNG", format!("{YOUNG}u")), ("BIOME_COUNT", format!("{}u", biome::COUNT)), ("ROCK_COUNT", format!("{}u", rock::COUNT)),
        ("ROCK_KIND_BITS", rock::KIND_BITS.to_string()), ("ROCK_BEDDED", format!("{bedded}u")), ("ROCK_ZONES", format!("uint4({a}, {b}, {c}, {d})")),
        ("TINT_COUNT", format!("{}u", biome::COUNT + tint::COUNT))] { all.push((name.into(), value)) }
    all
}

/// `Form::FallenLog` as the shaders spell it, `fallenLog`.
fn spelled(form: Form) -> String { let name = format!("{form:?}"); name[..1].to_lowercase() + &name[1..] }

/// The Slang module that declares every shared record, and how each species is shaded.
pub fn slang() -> String {
    let mut text = String::from("implementing orogen;\n\n");
    for r in records::RECORDS.iter().chain(passes::RECORDS) { text += &r.slang() }
    let names: Vec<_> = Form::ALL.map(spelled).into();
    let (mut cases, mut kept) = (String::new(), Vec::new());
    for (id, p) in PROFILES.iter().enumerate() {
        if p.form != Form::Plain { cases += &format!("    case {id}: return Form.{};\n", spelled(p.form)) }
        if p.evergreen { kept.push(format!("species == {id}")) }
    }
    text + &format!("bool evergreen(uint species) {{ return {}; }}\n\nenum Form {{ {} }}\n\nForm formOf(uint species) {{\n    switch (species) {{\n{cases}    }}\n    return Form.plain;\n}}\n",
        kept.join(" || "), names.join(", "))
}
