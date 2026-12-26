// Functions that the fragment shaders share.

// The error function, within 1.5e-7 (Abramowitz and Stegun, "Handbook of Mathematical Functions", 1964, 7.1.26).
fn erf(x: vec3f) -> vec3f {
    let t = 1.0 / (1.0 + 0.3275911 * abs(x));
    let polynomial =
        t * (0.254829592 + t * (-0.284496736 + t * (1.421413741 + t * (-1.453152027 + t * 1.061405429))));
    return sign(x) * (1.0 - polynomial * exp(-x * x));
}

// The fraction of the light of a spot that falls between two distances from its center, for each gun.
fn spread(low: f32, high: f32, sigma: vec3f) -> vec3f {
    let scale = 1.0 / (sqrt(2.0) * sigma);
    return 0.5 * (erf(high * scale) - erf(low * scale));
}
