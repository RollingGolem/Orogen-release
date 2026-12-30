//! Puts the models in video memory.
use crate::assets::{seeds, store::Model, views};
use crate::catalog::{layout::{FLAG_NEEDLES, VIEW_LAYERS}, par, records::*};
use crate::gpu;

/// The conifers with pictures, or the other trees that have some.
fn pictured<'a, 'b>(models: &'b [Model<'a>], conifers: bool) -> Vec<&'b Model<'a>> {
    models.iter().filter(|m| !m.views.is_empty() && (m.variant.flags & FLAG_NEEDLES != 0) == conifers).collect()
}

/// Loads every plant and stone, with the pictures of trees that show them in any weather, and gives the variants as the shaders read them.
pub fn load(models: &[Model]) -> Vec<Variant> {
    let trees = pictured(models, false);
    let each = views::WORDS;
    // Each block ends on a whole pair of clusters.
    let bytes = |m: &Model| size_of::<Cluster>() * (m.clusters.len() + 3) + 8 * (m.corners.len() + m.voxels.len()) + 3 * m.triangles.len();
    gpu::upload_model(models.len(), trees.len() * each, models.iter().map(bytes).sum());
    par::each(trees.len(), |t| gpu::picture(&views::expand(trees[t].views), t * each));
    gpu::upload_views(trees.len() * each);
    let firsts = par::map(models.len(), |k| {
        let m = &models[k];
        // Rays meet every kite, for they cannot grow a seed.
        let grown = seeds::grow(m);
        let whole = grown.model(m);
        gpu::mould(k as u32, &m.variant, whole.clusters, whole.corners, whole.triangles, whole.voxels);
        gpu::fill(m.clusters, m.corners, m.triangles, m.voxels)
    });
    // Of the conifers, then of the others.
    let mut views = [0; 2];
    let variants: Vec<_> = models.iter().zip(firsts).map(|(m, first)| {
        let next = &mut views[(m.variant.flags & FLAG_NEEDLES == 0) as usize];
        let v = Variant { first, count: m.clusters.len() as u32, views: *next, ..m.variant };
        if !m.views.is_empty() { *next += VIEW_LAYERS }
        v
    }).collect();
    gpu::upload_variants(&variants);
    variants
}

/// Fetches the pictures of conifers under snow for the next frames. Any thread.
pub fn fetch(models: &[Model]) {
    let trees = pictured(models, true);
    gpu::open_pictures(trees.len());
    for (t, tree) in trees.iter().enumerate() { gpu::fetch_picture(&views::expand(tree.views), t) }
    gpu::pictures_fetched();
}
