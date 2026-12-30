//! `Vertex::uv` layouts.
use super::packing::pack;
use crate::catalog::layout::*;

/// Marks the petiole that starts a `lamina` or `sprig` strip. Bits 0–1 hold each corner's code.
pub const STRIP_FOOT: u32 = 4;
/// Marks the sprig that is the spine of a twig, one whose tufts droop in two ranks, and one that ends in shoots. The turn of its tufts follows.
pub const SPINE: u32 = 8;
pub const COMB: u32 = 16;
pub const YOUNG: u32 = 32;
pub const TURN_SHIFT: u32 = 8;
/// How much snow a twig can lose before it sheds its load. Zero on twigs that bear none.
pub const SNOW_SHIFT: u32 = 21;
/// The corners of an unmapped shoot, above the largest bark girth.
pub const STEM: u32 = 0xffff_fff0;

/// Bark: the `turn` around a limb as a fraction, then the arc length along it and its girth in model heights.
pub fn bark(turn: f32, arc: f32, girth: f32) -> u32 {
    assert!(arc <= BARK_ARC_SPAN && girth <= BARK_GIRTH_SPAN);
    (turn * (1 << BARK_TURN_BITS) as f32) as u32
        | pack(arc / BARK_ARC_SPAN, BARK_ARC_SHIFT, BARK_ARC_BITS) | pack((girth / BARK_GIRTH_SPAN).sqrt(), BARK_GIRTH_SHIFT, BARK_GIRTH_BITS)
}
/// Rock scan atlas: 16 bits each for U and V over [-0.5, 1.5).
#[inline(always)]
pub fn atlas(u: f32, v: f32) -> u32 { let [u, v] = [u, v].map(|x| ((x + 0.5) * 32768.0).round() as u16 as u32); u | v << 16 }
/// Halfway between two points of the atlas.
#[inline(always)]
pub fn between(a: u32, b: u32) -> u32 { ((a & 0xffff) + (b & 0xffff)) / 2 | ((a >> 16) + (b >> 16)) / 2 << 16 }
/// Reed blade: position across in steps of a field, then along, then where it dries.
pub fn ribbon(across: u32, along: f32, dry: f32) -> u32 { across | pack(along, RIBBON_BITS, RIBBON_BITS) | pack(dry, 2 * RIBBON_BITS, RIBBON_BITS) }
