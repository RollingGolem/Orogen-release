//! The SplitMix64 finalizer and deterministic 24-bit samples.
pub const MIX_A: u64 = 0xBF58_476D_1CE4_E5B9;
pub const MIX_B: u64 = 0x94D0_49BB_1331_11EB;

#[inline(always)]
pub fn mix(value: u64) -> u64 {
    let v = (value ^ value >> 30).wrapping_mul(MIX_A);
    let v = (v ^ v >> 27).wrapping_mul(MIX_B);
    v ^ v >> 31
}
#[inline(always)]
pub fn unit(bits: u64) -> f32 { (bits >> 40) as f32 * (1.0 / 16_777_216.0) }

/// Hashes small keys in hardly any time, for maps in which nobody chooses keys that collide.
#[derive(Default)] pub struct Quick(u64);
impl std::hash::Hasher for Quick {
    fn finish(&self) -> u64 { mix(self.0) }
    fn write(&mut self, bytes: &[u8]) { for &b in bytes { self.write_u8(b) } }
    fn write_u8(&mut self, v: u8) { self.write_u64(v as u64) }
    fn write_u32(&mut self, v: u32) { self.write_u64(v as u64) }
    fn write_u64(&mut self, v: u64) { self.0 = (self.0.rotate_left(29) ^ v).wrapping_mul(MIX_A) }
    fn write_usize(&mut self, v: usize) { self.write_u64(v as u64) }
}
pub type Quickly = std::hash::BuildHasherDefault<Quick>;
