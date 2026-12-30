//! The colour of the ground where it lies bare, as satellites measured it in the month when the least on it was green. Set by hand in the book: White Sands, whose
//! gypsum they take for cloud, and all south of 60° S, which they see through ice alone and which got the colour of the High Arctic.
use super::{climate::laid, ground::Earth};

/// The bytes of `hues.u8`: four maps, the roots of the shares of red, green and blue light that the ground throws back, as eyes see it rather than the bands of the
/// satellites, and how sure they are. The sea takes after the land beside it.
pub fn bake(e: &Earth) -> Vec<u8> { laid(e, "hues") }
