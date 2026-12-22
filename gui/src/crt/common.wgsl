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

// The standard deviation of the spot of a beam that makes the phosphors emit the given light, from that of the beam
// with the largest current and from the exponent of the power law that relates its size to its current. The current is
// taken to be a sixth of the largest one at least (see `Spot`).
fn spot_size(light: vec3f, sigma: f32, blooming: f32) -> vec3f {
    return sigma * pow(max(light, vec3f(1.0 / 6.0)), vec3f(blooming));
}

// The afterglow of each phosphor (see `Afterglow`): the fraction of its light that is left at a reference time after
// it was struck, that time in seconds, the exponent of the power law that it decays by, the rate at which it decays
// exponentially, per second, the time after which its power law steepens and the exponent beyond it, and the time after
// which nothing is left of any of them.
struct Afterglow {
    level: vec3f,
    time: vec3f,
    exponent: vec3f,
    rate: vec3f,
    knee: vec3f,
    tail: vec3f,
    end: f32,
}

// Returns the fraction of its light that each phosphor emits, a time after it was struck, in seconds.
fn remaining(age: vec3f, afterglow: Afterglow) -> vec3f {
    var decay = afterglow.level * pow(min(age, afterglow.knee) / afterglow.time, -afterglow.exponent)
        * pow(max(age / afterglow.knee, vec3f(1.0)), -afterglow.tail)
        * exp(-(age - afterglow.time) * afterglow.rate);
    decay = select(decay, vec3f(0.0), age >= vec3f(afterglow.end));
    return select(min(decay, vec3f(1.0)), vec3f(1.0), age == vec3f(0.0));
}
