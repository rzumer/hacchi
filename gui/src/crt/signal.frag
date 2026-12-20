// Turns the voltages of the picture into the signals that reach the guns, and then into the light that the beam makes
// the phosphors emit. Each line of the picture is a row of the targets, with several samples per dot. The first target keeps the light of each phosphor when it was
// last struck, and the second one the time since then, from which the light that is left follows (see `Afterglow`).

// The voltage of each gun for each dot, from 0 for black to 1 for white.
uniform sampler2D u_picture;
// The targets of the previous frame.
uniform sampler2D u_previous_light;
uniform sampler2D u_previous_age;
// The time since the previous frame, in seconds.
uniform float u_elapsed;
// The exponent of the power law that turns a voltage into light.
uniform float u_gamma;
// The natural frequency of the video amplifiers in radians per dot, and their damping ratio (see `Amplifier`).
uniform float u_natural_frequency;
uniform float u_damping;
// The standard deviation of the noise, relative to the difference between black and white, and whether the signal is
// that of a single gun, which carries the same noise on the three channels.
uniform float u_noise;
uniform bool u_monochrome;
// The delay of the reflection of the signal on the cable in dots, and its level (see `Reflection`).
uniform float u_reflection_delay;
uniform float u_reflection_level;
// A number that changes with each frame, from which the noise is made.
uniform uint u_frame;
// The number of samples per dot.
uniform int u_samples;

OUTPUT(0) out vec4 f_light;
OUTPUT(1) out vec4 f_age;

// The age beyond which nothing is left of the light, in seconds, which keeps it within the range of the targets.
const float LONG_AGO = 1000.0;

// Returns the response of the video amplifiers to a step at time 0, at a time in dots.
float step_response(float time) {
    if (time <= 0.0) {
        return 0.0;
    }
    float root = sqrt(1.0 - u_damping * u_damping);
    float damped = u_natural_frequency * root;
    return 1.0 - exp(-u_damping * u_natural_frequency * time)
        * (cos(damped * time) + u_damping / root * sin(damped * time));
}

// Returns the voltage of each gun at a position on a line, in dots, after the video amplifiers. Each dot holds its
// voltage for the whole period of the dot clock, and the amplifiers respond to the steps between them, after them.
vec3 amplified(float x, int line) {
    int width = textureSize(u_picture, 0).x;
    vec3 voltage = vec3(0.0);
    // The response has settled within a thousandth of the step after 7 time constants of its envelope.
    float reach = 7.0 / (u_damping * u_natural_frequency);
    for (int dot = max(int(floor(x - reach)), 0); dot <= min(int(floor(x)), width - 1); dot++) {
        float weight = step_response(x - float(dot)) - step_response(x - float(dot) - 1.0);
        voltage += weight * texelFetch(u_picture, ivec2(dot, line), 0).rgb;
    }
    return voltage;
}

// Returns a random number with a standard normal distribution for each gun, which differs from one sample and one frame
// to the next. It is made from a hash of integers (Jarzynski and Olano, "Hash Functions for GPU Rendering", Journal of
// Computer Graphics Techniques, 2020, PCG3D) by the Box-Muller transform.
vec3 normal_noise(ivec2 position) {
    uvec3 v = uvec3(uvec2(position), u_frame) * 1664525u + 1013904223u;
    v.x += v.y * v.z; v.y += v.z * v.x; v.z += v.x * v.y;
    v ^= v >> 16u;
    v.x += v.y * v.z; v.y += v.z * v.x; v.z += v.x * v.y;
    vec3 uniform_values = (vec3(v >> 8u) + 0.5) / 16777216.0;
    // Each gun takes its own pair of values, the second of which is the next gun's first.
    vec3 radius = sqrt(-2.0 * log(uniform_values));
    return radius * cos(6.2831853 * uniform_values.yzx);
}

void main() {
    ivec2 position = ivec2(gl_FragCoord.xy);
    float x = (float(position.x) + 0.5) / float(u_samples);
    vec3 voltage = amplified(x, position.y) + u_reflection_level * amplified(x - u_reflection_delay, position.y);
    vec3 noise = normal_noise(position);
    voltage += u_noise * (u_monochrome ? noise.xxx : noise);
    vec3 struck = pow(max(voltage, 0.0), vec3(u_gamma));

    vec3 light = texelFetch(u_previous_light, position, 0).rgb;
    vec3 age = min(texelFetch(u_previous_age, position, 0).rgb + u_elapsed, LONG_AGO);
    // A phosphor that the beam strikes emits the light of the beam again, unless what is left of the last time is
    // brighter.
    bvec3 is_struck = greaterThan(struck, light * remaining(age));
    f_light = vec4(mix(light, struck, is_struck), 1.0);
    f_age = vec4(mix(age, vec3(0.0), is_struck), 1.0);
}
