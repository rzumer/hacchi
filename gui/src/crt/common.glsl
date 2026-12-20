// Functions that the fragment shaders share.

// The error function, within 1.5e-7 (Abramowitz and Stegun, "Handbook of Mathematical Functions", 1964, 7.1.26).
float erf(float x) {
    float t = 1.0 / (1.0 + 0.3275911 * abs(x));
    float polynomial =
        t * (0.254829592 + t * (-0.284496736 + t * (1.421413741 + t * (-1.453152027 + t * 1.061405429))));
    return sign(x) * (1.0 - polynomial * exp(-x * x));
}

// The fraction of the light of a spot that falls between two distances from its center, for each gun. A spot of no
// size puts all of it where its center is.
vec3 spread(float from, float to, vec3 sigma) {
    vec3 result;
    for (int gun = 0; gun < 3; gun++) {
        if (sigma[gun] > 0.0) {
            float scale = 1.0 / (sqrt(2.0) * sigma[gun]);
            result[gun] = 0.5 * (erf(to * scale) - erf(from * scale));
        } else {
            result[gun] = from <= 0.0 && 0.0 < to ? 1.0 : 0.0;
        }
    }
    return result;
}

// The standard deviation of the spot of a beam that makes the phosphors emit the given light, from that of the beam
// with the largest current and from the exponent of the power law that relates its size to its current. The current is
// taken to be a sixth of the largest one at least (see `Spot`).
vec3 spot_size(vec3 light, float sigma, float blooming) {
    return sigma * (blooming > 0.0 ? pow(max(light, 1.0 / 6.0), vec3(blooming)) : vec3(1.0));
}
