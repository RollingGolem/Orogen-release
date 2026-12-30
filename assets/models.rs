//! Grows every species and cuts each model into clusters, on all cores.
use super::{broadleafs::{self, palm}, cluster, conifers, dice, mesh, rocks::{cliffs, stacks, stones}, store, understory::{self, cactus, deadwood, meadow}};
use crate::catalog::{layout::*, par, species::*};
use std::{fs, io::Result};

/// Grows a variant of a species, or reads it from the scans under `root`. Each has a seed of its own, so that a new row in the catalog leaves
/// the shapes of the others alone.
fn grow(root: &str, id: u8, variant: usize) -> mesh::Asset {
    let (seed, grow): (u64, fn(dice::Rng, usize) -> mesh::Asset) = match id {
        CLIFF_LEDGE => return cliffs::cliff_ledge(root, variant),
        CLIFF_BUTTRESS => return cliffs::cliff_buttress(root, variant),
        LARGE_OUTCROP => return cliffs::large_outcrop(root, variant),
        MOSSY_BOULDER => return cliffs::mossy_boulder(root, variant),
        SEA_STACK => return stacks::sea_stack(root, dice::new(63, variant), variant),
        JUNGLE_EMERGENT => (3, broadleafs::jungle_emergent),
        BOREAL_SPRUCE => (4, conifers::boreal_spruce),
        ALPINE_PINE => (5, conifers::alpine_pine),
        OAK => (6, broadleafs::oak),
        SILVER_BIRCH => (7, broadleafs::silver_birch),
        CHERRY => (8, broadleafs::cherry),
        MAPLE => (9, broadleafs::maple),
        WILLOW => (10, broadleafs::willow),
        CYPRESS => (11, conifers::cypress),
        JUNGLE_CANOPY => (12, broadleafs::jungle_canopy),
        TROPICAL_PALM => (13, palm::tropical_palm),
        ACACIA => (14, broadleafs::acacia),
        LUSH_SHRUB => (17, understory::lush_shrub),
        BLOSSOM_SHRUB => (18, understory::blossom_shrub),
        JUNGLE_FERN => (19, understory::jungle_fern),
        ALPINE_HEATHER => (21, understory::alpine_heather),
        DESERT_SCRUB => (22, understory::desert_scrub),
        FALLEN_LOG => (25, deadwood::fallen_log),
        LUSH_GRASS => (26, meadow::lush_grass),
        WILDFLOWERS => (27, meadow::wildflowers),
        RIVER_COBBLES => (28, stones::river_cobbles),
        HAZEL => (32, understory::hazel),
        BULRUSH => (33, meadow::bulrush),
        TALUS => (34, stones::talus),
        FOREST_BEECH => (35, broadleafs::forest_beech),
        SILVER_FIR => (36, conifers::silver_fir),
        JUNGLE_LAUREL => (37, broadleafs::jungle_laurel),
        ALDER => (38, broadleafs::alder),
        BROKEN_SNAG => (39, deadwood::broken_snag),
        SAPLING => (40, broadleafs::sapling),
        YOUNG_FIR => (41, conifers::young_fir),
        TREE_FERN => (42, understory::tree_fern),
        BANK_WILLOW => (43, understory::bank_willow),
        MOUNTAIN_JUNIPER => (44, understory::mountain_juniper),
        WOOD_FERN => (45, understory::wood_fern),
        TUFTED_SEDGE => (46, meadow::tufted_sedge),
        STEPPE_TUSSOCK => (47, meadow::steppe_tussock),
        FALLEN_BOUGH => (48, deadwood::fallen_bough),
        SCRUB_OAK => (49, broadleafs::scrub_oak),
        WILD_GINGER => (50, understory::wild_ginger),
        RED_MANGROVE => (51, broadleafs::red_mangrove),
        RIVER_BAMBOO => (52, understory::river_bamboo),
        TAMARISK => (53, understory::tamarisk),
        WOOD_SORREL => (54, understory::wood_sorrel),
        HAWTHORN => (58, understory::hawthorn),
        REDWOOD => (59, conifers::redwood),
        POPPY => (60, meadow::poppy),
        BUTTERCUP => (61, meadow::buttercup),
        OLD_OAK => (62, broadleafs::old_oak),
        SAGEBRUSH => (64, understory::sagebrush),
        YUCCA => (65, understory::yucca),
        SAGUARO => (66, cactus::saguaro),
        _ => unreachable!("no species {id}"),
    };
    grow(dice::new(seed, variant), variant)
}

/// What takes long goes first, which keeps every core busy to the end.
const SLOWEST: [u8; 8] = [SEA_STACK, BOREAL_SPRUCE, REDWOOD, SILVER_FIR, ALPINE_PINE, CYPRESS, YOUNG_FIR, OLD_OAK];

/// Builds the models of all species that `folder` lacks, and gives the keys of all. A key hashes what a model is made from: `shaping` stands for
/// the sources that cut a mesh into clusters, and `pictures` for those that also picture a tree.
pub fn build(root: &str, folder: &str, shaping: u64, pictures: u64) -> Result<Vec<u64>> {
    let mut order: Vec<usize> = (0..COUNT * VARIANTS).collect();
    order.sort_by_key(|model| SLOWEST.iter().position(|&id| id as usize == model / VARIANTS).unwrap_or(SLOWEST.len()));
    let made = par::map(order.len(), |k| -> Result<u64> {
        let id = order[k] / VARIANTS;
        let mut asset = grow(root, id as u8, order[k] % VARIANTS);
        if PROFILES[id].rock { asset.flags |= FLAG_ROCK }
        // Trees that are drawn from pictures far away.
        let pictured = asset.flags & FLAG_NEEDLES != 0 || id as u8 == BROKEN_SNAG;
        let key = asset.hash(if pictured { pictures } else { shaping });
        let path = store::path(folder, key);
        if !fs::exists(&path)? { store::save(&path, &cluster::hierarchy(&asset, pictured))? }
        Ok(key)
    });
    let mut keys = vec![0; order.len()];
    for (model, key) in order.into_iter().zip(made) { keys[model] = key? }
    Ok(keys)
}
