// Turns the voltages of the picture into the light that the beam makes the phosphors emit. Each line of the picture is
// a row of the targets, with several samples per dot. The first target keeps the light of each phosphor when it was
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
// The number of samples per dot.
uniform int u_samples;

OUTPUT(0) out vec4 f_light;
OUTPUT(1) out vec4 f_age;

// The age beyond which nothing is left of the light, in seconds, which keeps it within the range of the targets.
const float LONG_AGO = 1000.0;

void main() {
    ivec2 position = ivec2(gl_FragCoord.xy);
    vec3 voltage = texelFetch(u_picture, ivec2(position.x / u_samples, position.y), 0).rgb;
    vec3 struck = pow(voltage, vec3(u_gamma));

    vec3 light = texelFetch(u_previous_light, position, 0).rgb;
    vec3 age = min(texelFetch(u_previous_age, position, 0).rgb + u_elapsed, LONG_AGO);
    // A phosphor that the beam strikes emits the light of the beam again, unless what is left of the last time is
    // brighter.
    bvec3 is_struck = greaterThan(struck, light * remaining(age));
    f_light = vec4(mix(light, struck, is_struck), 1.0);
    f_age = vec4(mix(age, vec3(0.0), is_struck), 1.0);
}
