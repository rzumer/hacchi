// Returns a number from 0 to 1 that looks random, for a pixel (C. Wellons, "Prospecting for Hash Functions", 2018,
// lowbias32).
fn hash(pixel: vec2u) -> f32 {
    var h = (pixel.x * 0x9E3779B9u) ^ pixel.y;
    h ^= h >> 16u;
    h *= 0x7FEB352Du;
    h ^= h >> 15u;
    h *= 0x846CA68Bu;
    h ^= h >> 16u;
    return f32(h) / 4294967295.0;
}

// Returns the noise of a pixel, from -1 to 1 with a triangular distribution. Added to a color before it is rounded, in
// steps of the rounding, it hides the steps in faint gradients without changing the average color.
fn noise(pixel: vec2u) -> f32 {
    return hash(pixel) + hash(pixel + vec2u(7919u, 104729u)) - 1.0;
}
