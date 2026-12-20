// Turns the voltages of the picture into the light that the beam makes the phosphors emit. Each line of the picture is
// a row of the target, with several samples per dot.

// The voltage of each gun for each dot, from 0 for black to 1 for white.
uniform sampler2D u_picture;
// The exponent of the power law that turns a voltage into light.
uniform float u_gamma;
// The number of samples per dot.
uniform int u_samples;

out vec4 f_light;

void main() {
    ivec2 position = ivec2(gl_FragCoord.xy);
    vec3 voltage = texelFetch(u_picture, ivec2(position.x / u_samples, position.y), 0).rgb;
    f_light = vec4(pow(voltage, vec3(u_gamma)), 1.0);
}
