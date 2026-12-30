//! What `water` finds of the streams of a patch and `lines` draws.

/// The streams of a patch, cut into reaches where they meet, where they enter it and where they leave it. A sample is `row * N + column` of the patch.
#[derive(Clone, Default)]
pub struct Traced {
    /// The sample at which each reach begins, in rising order, and where its samples begin in the lists below, with one more entry at the end.
    pub first: Vec<u32>,
    pub start: Vec<u32>,
    /// The reach that comes next, or how it ends: `ENDS`, `SEA`, `ICE`, or `OUT - d` where its last step `d` leads out of the patch.
    pub link: Vec<i32>,
    /// Cubic metres a second at both ends, after what the ground and the air drink on the way.
    pub flow: Vec<[f32; 2]>,
    /// Of each sample: the step to the next one (`STEPS`) with the marks `WATER` and `FLAT`; how many hundredths of the way to the sample on its left the valley lies
    /// deepest; the ground there as a code; and how many samples to either side lie no higher than its banks may.
    pub steps: Vec<u8>,
    pub aside: Vec<i8>,
    pub heights: Vec<u16>,
    pub room: Vec<u8>,
}
pub const ENDS: i32 = -1;
pub const SEA: i32 = -2;
pub const ICE: i32 = -3;
pub const OUT: i32 = -4;
/// Ways to the samples around one: columns east and rows north.
pub const STEPS: [(i32, i32); 8] = [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)];
/// Marks beside a step: in a lake or a wide river, in a lake.
pub const WATER: u8 = 8;
pub const FLAT: u8 = 16;

/// Where a stream crosses the edge of a patch: the sample it leaves, on the whole lattice, and the step by which it does; its flow after losses; and the level of its
/// water there, in metres above the sea.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crossing { pub x: i32, pub y: i32, pub step: u8, pub flow: f32, pub level: f32 }
