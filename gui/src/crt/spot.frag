// Spreads the light of each line horizontally, by the width of the beam spot. The light of each sample is spread by
// a spot whose size depends on the current of the beam that lit it, which is in proportion to the light.

// The light of each phosphor when it was last struck, and the time since, with several samples per dot.
uniform sampler2D u_light;
uniform sampler2D u_age;
// The standard deviation of the spot in samples, at the largest current of the beam.
uniform float u_sigma;
// The exponent of the power law that relates the size of the spot to the current of the beam (see `Spot`).
uniform float u_blooming;

out vec4 f_light;

void main() {
    ivec2 position = ivec2(gl_FragCoord.xy);
    int width = textureSize(u_light, 0).x;
    int radius = int(ceil(3.0 * u_sigma));
    vec3 light = vec3(0.0);
    for (int offset = -radius; offset <= radius; offset++) {
        int x = position.x - offset;
        if (x < 0 || x >= width) {
            continue;
        }
        ivec2 sample_position = ivec2(x, position.y);
        vec3 source =
            texelFetch(u_light, sample_position, 0).rgb * remaining(texelFetch(u_age, sample_position, 0).rgb);
        vec3 sigma = spot_size(source, u_sigma, u_blooming);
        light += source * spread(float(offset) - 0.5, float(offset) + 0.5, sigma);
    }
    f_light = vec4(light, 1.0);
}
