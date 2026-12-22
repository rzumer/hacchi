// Turns the voltages of the picture into the signals that reach the guns, and then into the light that the beam makes
// the phosphors emit. Each line of the picture is a row of the targets, with several samples per dot. The first target
// keeps the light of each phosphor when it was last struck, and the second one the time since then, from which the
// light that is left follows (see `Afterglow`).

struct Uniforms {
    afterglow: Afterglow,
    // The time since the previous frame, in seconds.
    elapsed: f32,
    // The exponent of the power law that turns a voltage into light.
    gamma: f32,
    // The natural frequency of the video amplifiers in radians per dot, and their damping ratio (see `Amplifier`).
    natural_frequency: f32,
    damping: f32,
    // The standard deviation of the noise, relative to the difference between black and white, and whether the signal
    // is that of a single gun, which carries the same noise on the three channels.
    noise: f32,
    monochrome: u32,
    // The delay of the reflection of the signal on the cable in dots, and its level (see `Reflection`).
    reflection_delay: f32,
    reflection_level: f32,
    // A number that changes with each frame, from which the noise is made.
    frame: u32,
    // The number of samples per dot.
    samples: i32,
}

@group(0) @binding(0) var<uniform> u: Uniforms;
// The voltage of each gun for each dot, from 0 for black to 1 for white.
@group(0) @binding(1) var u_picture: texture_2d<f32>;
// The targets of the previous frame.
@group(0) @binding(2) var u_previous_light: texture_2d<f32>;
@group(0) @binding(3) var u_previous_age: texture_2d<f32>;

struct Output {
    @location(0) light: vec4f,
    @location(1) age: vec4f,
}

// The age beyond which nothing is left of the light, in seconds, which keeps it within the range of the targets.
const LONG_AGO = 1000.0;

// Returns the response of the video amplifiers to a step at time 0, at a time in dots.
fn step_response(time: f32) -> f32 {
    if (time <= 0.0) {
        return 0.0;
    }
    let root = sqrt(1.0 - u.damping * u.damping);
    let damped = u.natural_frequency * root;
    return 1.0 - exp(-u.damping * u.natural_frequency * time)
        * (cos(damped * time) + u.damping / root * sin(damped * time));
}

// Returns the voltage of each gun at a position on a line, in dots, after the video amplifiers. Each dot holds its
// voltage for the whole period of the dot clock, and the amplifiers respond to the steps between them, after them.
fn amplified(x: f32, line: i32) -> vec3f {
    let width = i32(textureDimensions(u_picture).x);
    var voltage = vec3f(0.0);
    // The response has settled within a thousandth of the step after 7 time constants of its envelope.
    let reach = 7.0 / (u.damping * u.natural_frequency);
    for (var dot = max(i32(floor(x - reach)), 0); dot <= min(i32(floor(x)), width - 1); dot++) {
        let weight = step_response(x - f32(dot)) - step_response(x - f32(dot) - 1.0);
        voltage += weight * textureLoad(u_picture, vec2i(dot, line), 0).rgb;
    }
    return voltage;
}

// Returns a random number with a standard normal distribution for each gun, which differs from one sample and one frame
// to the next. It is made from a hash of integers (Jarzynski and Olano, "Hash Functions for GPU Rendering", Journal of
// Computer Graphics Techniques, 2020, PCG3D) by the Box-Muller transform.
fn normal_noise(position: vec2i) -> vec3f {
    var v = vec3u(vec2u(position), u.frame) * 1664525u + 1013904223u;
    v.x += v.y * v.z; v.y += v.z * v.x; v.z += v.x * v.y;
    v ^= v >> vec3u(16u);
    v.x += v.y * v.z; v.y += v.z * v.x; v.z += v.x * v.y;
    let uniform_values = (vec3f(v >> vec3u(8u)) + 0.5) / 16777216.0;
    // Each gun takes its own pair of values, the second of which is the next gun's first.
    let radius = sqrt(-2.0 * log(uniform_values));
    return radius * cos(6.2831853 * uniform_values.yzx);
}

@fragment
fn main(@builtin(position) fragment: vec4f) -> Output {
    let position = vec2i(fragment.xy);
    let x = (f32(position.x) + 0.5) / f32(u.samples);
    var voltage = amplified(x, position.y) + u.reflection_level * amplified(x - u.reflection_delay, position.y);
    let noise = normal_noise(position);
    voltage += u.noise * select(noise, noise.xxx, u.monochrome != 0u);
    let struck = pow(max(voltage, vec3f(0.0)), vec3f(u.gamma));

    let light = textureLoad(u_previous_light, position, 0).rgb;
    let age = min(textureLoad(u_previous_age, position, 0).rgb + u.elapsed, vec3f(LONG_AGO));
    // A phosphor that the beam strikes emits the light of the beam again, unless what is left of the last time is
    // brighter.
    let is_struck = struck > light * remaining(age, u.afterglow);
    return Output(
        vec4f(select(light, struck, is_struck), 1.0),
        vec4f(select(age, vec3f(0.0), is_struck), 1.0),
    );
}
