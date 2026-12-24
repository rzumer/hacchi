//! Weak cells, which are read differently at each revolution. In the dump of WiBArm, a game of the PC-8801, 45% of them
//! have a transition on average, taken here as a half.

/// Returns whether a weak cell has a transition in the given revolution, from the function that mixes the bits of the
/// SplitMix64 generator (Steele, Lea and Flood, "Fast Splittable Pseudorandom Number Generators", 2014, fig. 17).
pub fn noise(revolution: u64, position: usize) -> bool {
    let seed = (revolution << 32 | position as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let seed = (seed ^ seed >> 30).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    let seed = (seed ^ seed >> 27).wrapping_mul(0x94D0_49BB_1331_11EB);
    (seed ^ seed >> 31) & 1 != 0
}
