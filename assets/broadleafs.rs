//! Branching trees. Lengths are in the mesh's units before its fit to unit height, angles in radians.
pub mod growth;
pub mod palm;
use super::{dice::Rng, mesh::{Asset, Bark}};
use crate::catalog::species::YOUNG;
use growth::{Broadleaf, Course, Foliage::*, Leaves, Lianas, Roots, Stock};

/// What most trees share.
const TREE: Broadleaf = Broadleaf {
    roots: Roots { depth: 0.06, radius: 0.024, flute: 0.4, lobes: 6, bark: Bark::Ridged },
    stock: Stock::Flare, twin: false, height: [0.20; 2], tilt: [0.0; 2], trunk_radius: [0.024, 0.017], trunk_gnarl: 0.25,
    limbs_from: 0.60, whorled: false, limbs: [6, 6], reach: [1.0; 2], limb_tilt: [1.0, 0.5], limb_length: [0.4, 0.4], limb_girth: 0.7,
    levels: 3, forks: 3, spread: 0.70, shrink: 0.62, branch_gnarl: 0.25, flatten: 0.0, course: course(0.05), droop: 0.0, lianas: None,
    foliage: Clusters { radius: 0.06, squash: 0.7 }, leaves: Leaves { budget: 30000, length: 0.007, aspect: 0.5, shoot: 0.3 },
    opposite: false, lobed: false, colours: [[0.14, 0.11, 0.095], [0.061, 0.114, 0.040], [0.146, 0.204, 0.061]],
};
/// Drawn-up stems in the shade of a taller generation.
const POLE: Broadleaf = Broadleaf {
    roots: Roots { depth: 0.065, radius: 0.013, flute: 0.6, lobes: 5, bark: Bark::Ridged },
    stock: Stock::Buttress, height: [0.70, 0.82], tilt: [0.01, 0.11], trunk_radius: [0.012, 0.004], trunk_gnarl: 0.075,
    limbs: [9, 12], reach: [0.66, 0.91], levels: 2, spread: 0.64, shrink: 0.63, branch_gnarl: 0.19,
    foliage: Clusters { radius: 0.062, squash: 0.78 }, leaves: Leaves { budget: 28000, length: 0.0082, aspect: 0.58, shoot: 0.27 },
    colours: [[0.143, 0.13, 0.107], [0.089, 0.150, 0.052], [0.160, 0.217, 0.070]], ..TREE
};

const fn course(bend: f32) -> Course { Course { bend, twist: 0.0, ceiling: f32::INFINITY } }

pub fn jungle_emergent(r: Rng, variant: usize) -> Asset {
    let (height, limbs_from, ceiling) = if variant < YOUNG { ([0.40, 0.48], 0.68, 0.80) } else { ([0.58, 0.68], 0.84, 0.92) };
    Broadleaf {
        roots: Roots { depth: 0.10, radius: 0.020, flute: 1.2, lobes: 5 + variant % 2, ..TREE.roots },
        height, trunk_radius: [0.018, 0.008], trunk_gnarl: 0.085, limbs_from, limbs: [7, 9], reach: [0.35, 0.46],
        limb_tilt: [1.24, 0.42], limb_length: [0.49, 0.32], spread: 0.80, shrink: 0.64, branch_gnarl: 0.28, flatten: 0.15,
        course: Course { ceiling, ..course(0.07) }, lianas: Some(Lianas { count: 14, drop: [0.15, 0.40] }),
        foliage: Clusters { radius: 0.060, squash: 0.74 }, leaves: Leaves { budget: 51000, length: 0.0078, aspect: 0.61, shoot: 0.26 },
        colours: [[0.086, 0.073, 0.054], [0.042, 0.082, 0.027], [0.119, 0.178, 0.051]], ..TREE
    }.grow(r)
}

pub fn oak(r: Rng, variant: usize) -> Asset {
    let (height, limbs_from) = if variant < YOUNG { ([0.16, 0.22], 0.36) } else { ([0.25, 0.38], 0.44) };
    Broadleaf {
        roots: Roots { depth: 0.08, radius: 0.020, flute: 0.92, lobes: 7, ..TREE.roots }, stock: Stock::Buttress,
        height, tilt: [0.04, 0.18], trunk_radius: [0.018, 0.010], trunk_gnarl: 0.28, limbs_from, limbs: [7, 9], reach: [0.40, 0.50],
        limb_tilt: [1.28, 0.24], limb_length: [0.56, 0.50], spread: 0.75, branch_gnarl: 0.36,
        foliage: Clusters { radius: 0.064, squash: 0.80 }, leaves: Leaves { budget: 84000, length: 0.0060, aspect: 0.56, shoot: 0.32 },
        lobed: true, colours: [[0.081, 0.061, 0.043], [0.071, 0.124, 0.040], [0.138, 0.199, 0.055]], ..TREE
    }.grow(r)
}

pub fn old_oak(r: Rng, variant: usize) -> Asset {
    Broadleaf {
        roots: Roots { depth: 0.11, radius: 0.030, flute: 1.0, lobes: 6, ..TREE.roots }, stock: Stock::Buttress,
        height: [0.32, 0.47], tilt: [0.13, 0.25], trunk_radius: [0.029, 0.014], trunk_gnarl: 0.27, limbs_from: 0.45, limbs: [6, 8],
        reach: [0.53, 0.67], limb_tilt: [1.43, 0.24], limb_length: [0.45, 0.34], spread: 0.84, shrink: 0.64, branch_gnarl: 0.40,
        course: Course { bend: 0.078, twist: 0.088, ceiling: 0.87 }, foliage: Clusters { radius: 0.061, squash: 0.70 },
        leaves: Leaves { budget: 53400, length: 0.0071, aspect: 0.55, shoot: 0.23 },
        lianas: (variant % 2 == 1).then_some(Lianas { count: 9, drop: [0.11, 0.34] }),
        colours: [[0.054, 0.045, 0.037], [0.042, 0.083, 0.041], [0.118, 0.142, 0.044]], ..TREE
    }.grow(r)
}

pub fn forest_beech(r: Rng, variant: usize) -> Asset {
    // Crowns reach low on the trees that had light, and high on those that grew in a crowd.
    let limbs_from = [0.18, 0.26, 0.24, 0.34, 0.29, 0.42][variant];
    Broadleaf { limbs_from, limbs: [13, 17], limb_tilt: [1.22, 0.42], limb_length: [0.31, 0.12], twin: variant == 3, ..POLE }.grow(r)
}

pub fn jungle_laurel(r: Rng, variant: usize) -> Asset {
    Broadleaf {
        tilt: [0.02, 0.17], limbs_from: if variant < YOUNG { 0.31 } else { 0.54 }, limb_tilt: [1.35, 0.55], limb_length: [0.18, 0.13],
        flatten: 0.12, lianas: Some(Lianas { count: 3, drop: [0.12, 0.37] }),
        leaves: Leaves { budget: 13500, length: 0.0093, aspect: 0.45, shoot: 0.30 },
        colours: [[0.087, 0.081, 0.059], [0.034, 0.070, 0.024], [0.101, 0.145, 0.041]], ..POLE
    }.grow(r)
}

pub fn red_mangrove(r: Rng, variant: usize) -> Asset {
    Broadleaf {
        roots: Roots { depth: 0.15, radius: 0.026, flute: 0.58, lobes: 8 + variant, ..POLE.roots }, stock: Stock::Prop,
        height: [0.39, 0.62], tilt: [0.06, 0.39], trunk_radius: [0.026, 0.011], trunk_gnarl: 0.21, limbs_from: 0.48, reach: [0.58, 0.88],
        limb_tilt: [1.47, 0.44], limb_length: [0.32, 0.19], branch_gnarl: 0.29, flatten: 0.15,
        foliage: Clusters { radius: 0.085, squash: 0.72 }, leaves: Leaves { budget: 14200, length: 0.0109, aspect: 0.54, shoot: 0.18 },
        colours: [[0.102, 0.053, 0.038], [0.037, 0.071, 0.025], [0.138, 0.175, 0.049]], ..POLE
    }.grow(r)
}

pub fn alder(r: Rng, variant: usize) -> Asset {
    Broadleaf {
        twin: variant % 2 == 0, tilt: [0.10, 0.33], trunk_gnarl: 0.16, limbs_from: 0.25, limb_length: [0.25, 0.13], limb_tilt: [1.32, 0.38],
        leaves: Leaves { budget: 18600, length: 0.0101, aspect: 0.76, shoot: 0.29 },
        colours: [[0.084, 0.069, 0.048], [0.057, 0.104, 0.040], [0.115, 0.170, 0.060]], ..POLE
    }.grow(r)
}

pub fn sapling(r: Rng, variant: usize) -> Asset {
    Broadleaf {
        roots: Roots { radius: 0.009, ..POLE.roots }, stock: Stock::Flare, twin: variant == 1, tilt: [0.04, 0.24],
        trunk_radius: [0.008, 0.002], limbs_from: if variant < YOUNG { 0.14 } else { 0.28 }, limbs: [6, 9], reach: [0.60, 0.96],
        limb_tilt: [1.23, 0.19], limb_length: [0.21, 0.10], foliage: Clusters { radius: 0.058, squash: 0.80 },
        leaves: Leaves { budget: 15000, length: 0.0085, aspect: 0.62, shoot: 0.31 },
        colours: [[0.093, 0.074, 0.051], [0.067, 0.124, 0.041], [0.148, 0.205, 0.065]], ..POLE
    }.grow(r)
}

pub fn scrub_oak(r: Rng, variant: usize) -> Asset {
    Broadleaf {
        twin: variant % 2 == 0, height: [0.29, 0.47], tilt: [0.15, 0.47], trunk_radius: [0.023, 0.011], trunk_gnarl: 0.36, limbs_from: 0.33,
        limbs: [6, 8], reach: [0.59, 0.94], limb_tilt: [1.54, 0.47], limb_length: [0.32, 0.19], spread: 0.82, branch_gnarl: 0.33, flatten: 0.12,
        foliage: Clusters { radius: 0.081, squash: 0.66 }, leaves: Leaves { budget: 17000, length: 0.0106, aspect: 0.66, shoot: 0.24 },
        lobed: true, colours: [[0.093, 0.067, 0.043], [0.067, 0.084, 0.033], [0.128, 0.137, 0.049]], ..POLE
    }.grow(r)
}

pub fn silver_birch(r: Rng, variant: usize) -> Asset {
    let (limbs_from, limbs) = if variant < YOUNG { (0.18, [14; 2]) } else { (0.32, [22; 2]) };
    Broadleaf {
        roots: Roots { depth: 0.05, radius: 0.009, flute: 0.1, lobes: 6, bark: Bark::Mapped }, twin: variant % 3 == 1,
        height: [0.90; 2], tilt: [0.03, 0.09], trunk_radius: [0.0085, 0.0018], trunk_gnarl: 0.05, limbs_from, limbs,
        limb_tilt: [0.85, 0.30], limb_length: [0.25, 0.08], limb_girth: 0.42, levels: 2, spread: 0.60, shrink: 0.65, branch_gnarl: 0.15,
        droop: 0.45, foliage: Clusters { radius: 0.046, squash: 1.15 }, leaves: Leaves { budget: 54000, length: 0.0063, aspect: 0.62, shoot: 0.35 },
        colours: [[0.50, 0.475, 0.43], [0.069, 0.121, 0.042], [0.139, 0.189, 0.059]], ..TREE
    }.grow(r)
}

pub fn cherry(r: Rng, variant: usize) -> Asset {
    Broadleaf {
        roots: Roots { radius: 0.026, ..TREE.roots }, height: if variant < YOUNG { [0.36; 2] } else { [0.50; 2] }, tilt: [0.38; 2],
        trunk_radius: [0.026, 0.016], trunk_gnarl: 0.12, limbs_from: 0.55, limbs: [5, 5], reach: [0.45, 0.55],
        limb_tilt: [1.20, 0.75], limb_length: [0.45, 0.40], shrink: 0.60, branch_gnarl: 0.18, flatten: 0.30, course: course(0.03),
        foliage: Clusters { radius: 0.052, squash: 0.55 }, leaves: Leaves { budget: 32000, length: 0.0072, aspect: 0.50, shoot: 0.33 },
        colours: [[0.14, 0.085, 0.075], [0.054, 0.101, 0.038], [0.127, 0.178, 0.058]], ..TREE
    }.grow(r)
}

pub fn maple(r: Rng, variant: usize) -> Asset {
    Broadleaf {
        height: if variant < YOUNG { [0.17; 2] } else { [0.20, 0.26] }, tilt: [0.12; 2], trunk_gnarl: 0.22, reach: [0.42, 0.52],
        limb_tilt: [0.75, 0.40], limb_length: [0.40, 0.36], flatten: 0.25, course: course(0.03),
        foliage: Clusters { radius: 0.052, squash: 0.45 }, leaves: Leaves { budget: 54400, length: 0.0055, aspect: 0.76, shoot: 0.35 },
        opposite: true, lobed: true, ..TREE
    }.grow(r)
}

pub fn willow(r: Rng, variant: usize) -> Asset {
    Broadleaf {
        roots: Roots { depth: 0.07, radius: 0.030, flute: 0.7, ..TREE.roots }, height: if variant < YOUNG { [0.30; 2] } else { [0.42; 2] },
        tilt: [0.20; 2], trunk_radius: [0.030, 0.022], trunk_gnarl: 0.18, limb_tilt: [1.00, 0.65], limb_length: [0.32, 0.27],
        levels: 2, forks: 4, spread: 0.65, shrink: 0.65, branch_gnarl: 0.20, course: course(-0.03),
        foliage: Strands { length: 0.40 }, leaves: Leaves { budget: 72000, length: 0.0101, aspect: 0.20, shoot: 0.35 },
        colours: [[0.15, 0.13, 0.095], [0.067, 0.110, 0.041], [0.138, 0.184, 0.063]], ..TREE
    }.grow(r)
}

pub fn jungle_canopy(r: Rng, variant: usize) -> Asset {
    Broadleaf {
        roots: Roots { depth: 0.08, radius: 0.019, flute: 1.1, lobes: 5, ..TREE.roots }, stock: Stock::Buttress,
        height: if variant < YOUNG { [0.34, 0.44] } else { [0.49, 0.61] }, tilt: [0.02, 0.15], trunk_radius: [0.0145, 0.009],
        trunk_gnarl: 0.10, limbs_from: 0.70, reach: [0.30, 0.41], limb_tilt: [1.21, 0.58], limb_length: [0.49, 0.38], spread: 0.75,
        flatten: 0.10, course: course(0.06), lianas: Some(Lianas { count: 5, drop: [0.10, 0.25] }),
        foliage: Clusters { radius: 0.058, squash: 0.70 }, leaves: Leaves { budget: 34600, length: 0.0065, aspect: 0.56, shoot: 0.27 },
        colours: [[0.11, 0.095, 0.075], [0.034, 0.076, 0.023], [0.097, 0.165, 0.042]], ..TREE
    }.grow(r)
}

pub fn acacia(r: Rng, variant: usize) -> Asset {
    let (height, ceiling) = if variant < YOUNG { ([0.14; 2], 0.69) } else { ([0.20; 2], 0.75) };
    Broadleaf {
        roots: Roots { flute: 0.5, lobes: 5, ..TREE.roots }, height, tilt: [0.10; 2], trunk_radius: [0.024, 0.019],
        limbs_from: 1.00, whorled: true, limbs: [3, 4], reach: [0.55, 0.68], limb_tilt: [0.32, 0.45], limb_length: [0.60; 2],
        spread: 0.80, shrink: 0.55, flatten: 0.35, course: Course { ceiling, ..course(0.0) },
        foliage: Clusters { radius: 0.060, squash: 0.22 }, leaves: Leaves { budget: 40800, length: 0.0055, aspect: 0.48, shoot: 0.32 },
        colours: [[0.22, 0.17, 0.12], [0.097, 0.125, 0.047], [0.161, 0.186, 0.067]], ..TREE
    }.grow(r)
}
