// Functions that the fragment shaders share.

// The error function, within 1.5e-7 (Abramowitz and Stegun, "Handbook of Mathematical Functions", 1964, 7.1.26).
float erf(float x) {
    float t = 1.0 / (1.0 + 0.3275911 * abs(x));
    float polynomial =
        t * (0.254829592 + t * (-0.284496736 + t * (1.421413741 + t * (-1.453152027 + t * 1.061405429))));
    return sign(x) * (1.0 - polynomial * exp(-x * x));
}

// The fraction of the light of a spot that falls between two distances from its center, for each gun.
vec3 spread(float from, float to, vec3 sigma) {
    vec3 result;
    for (int gun = 0; gun < 3; gun++) {
        float scale = 1.0 / (sqrt(2.0) * sigma[gun]);
        result[gun] = 0.5 * (erf(to * scale) - erf(from * scale));
    }
    return result;
}

// The standard deviation of the spot of a beam that makes the phosphors emit the given light, from that of the beam
// with the largest current and from the exponent of the power law that relates its size to its current. The current is
// taken to be a sixth of the largest one at least (see `Spot`).
vec3 spot_size(vec3 light, float sigma, float blooming) {
    return sigma * pow(max(light, 1.0 / 6.0), vec3(blooming));
}

// The afterglow of each phosphor (see `Afterglow`): the fraction of its light that is left at a reference time after
// it was struck, that time in seconds, the exponent of the power law that it decays by, the rate at which it decays
// exponentially, per second, the time after which its power law steepens and the exponent beyond it, and the time after
// which nothing is left of any of them.
uniform vec3 u_afterglow_level;
uniform vec3 u_afterglow_time;
uniform vec3 u_afterglow_exponent;
uniform vec3 u_afterglow_rate;
uniform vec3 u_afterglow_knee;
uniform vec3 u_afterglow_tail;
uniform float u_afterglow_end;

// Returns the fraction of its light that each phosphor emits, a time after it was struck, in seconds.
vec3 remaining(vec3 age) {
    vec3 decay = u_afterglow_level * pow(min(age, u_afterglow_knee) / u_afterglow_time, -u_afterglow_exponent)
        * pow(max(age / u_afterglow_knee, 1.0), -u_afterglow_tail) * exp(-(age - u_afterglow_time) * u_afterglow_rate);
    decay = mix(decay, vec3(0.0), greaterThanEqual(age, vec3(u_afterglow_end)));
    return mix(min(decay, 1.0), vec3(1.0), equal(age, vec3(0.0)));
}
