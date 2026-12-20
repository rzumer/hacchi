// Draws the screen of the tube as it is seen from the front: the light of the lines, spread vertically between them by
// the beam spot, on the glass of the tube.
//
// Positions on the screen are in millimeters from its center, with y upward. Those on the glass are measured along
// its surface. Positions in the picture are in dots from its left edge and in lines from its top edge.

// The light of each line, spread horizontally, with several samples per dot.
uniform sampler2D u_lines;
uniform int u_samples;
// The lower left corner of the viewport and its size, in pixels.
uniform vec2 u_origin;
uniform vec2 u_size;

// The size of the area of the glass that the picture covers, in millimeters.
uniform vec2 u_glass;
// The distances from the center of the plane of the viewport at which the edges of the picture are seen, in
// millimeters (see `edges`).
uniform vec2 u_edges;
// The radius of the faceplate, and the distance from the eye of the viewer to it, in millimeters. A radius of 0 is a
// flat faceplate.
uniform float u_radius;
uniform float u_distance;

// The standard deviation of the spot in lines at the largest current of the beam, or 0 for lines that fill the space
// between them, and the exponent of the power law that relates its size to the current.
uniform float u_sigma;
uniform float u_blooming;

// The color that each phosphor emits, in the linear sRGB space.
uniform mat3 u_phosphors;

out vec4 f_color;

// Returns the position on the glass that is seen through a point of the plane of the viewport, which touches the
// faceplate at its center. The viewer looks at the center of the faceplate, which is a sphere.
vec2 glass(vec2 point) {
    if (u_radius == 0.0) {
        return point;
    }
    // The ray from the eye through the point meets the sphere, whose center is behind the plane, where
    // |eye + t * (point - eye) - center|² = radius², with the eye at z = distance and the center at z = -radius.
    float a = dot(point, point) + u_distance * u_distance;
    float b = -2.0 * u_distance * (u_distance + u_radius);
    float c = u_distance * (u_distance + 2.0 * u_radius);
    float t = (-b - sqrt(b * b - 4.0 * a * c)) / (2.0 * a);
    vec3 hit = vec3(t * point, u_distance * (1.0 - t));
    // The angles from the center of the sphere, along both axes, give the distances along the glass.
    return u_radius * atan(hit.xy, vec2(hit.z + u_radius));
}

// Returns the light of each gun, averaged over a range of samples of a line.
vec3 line_light(int line, float from, float to) {
    ivec2 size = textureSize(u_lines, 0);
    vec3 light = vec3(0.0);
    // Each tap blends two samples, so that taps that are 2 samples apart cover them all.
    int taps = int(clamp(ceil((to - from) / 2.0), 1.0, 8.0));
    for (int tap = 0; tap < taps; tap++) {
        float x = mix(from, to, (float(tap) + 0.5) / float(taps));
        if (x >= 0.0 && x < float(size.x)) {
            light += texture(u_lines, vec2(x, float(line) + 0.5) / vec2(size)).rgb;
        }
    }
    return light / float(taps);
}

// The fraction of the light of a line that falls between two distances from its center, in lines, for each gun.
vec3 line_spread(float from, float to, vec3 sigma) {
    if (u_sigma == 0.0) {
        return vec3(max(min(to, 0.5) - max(from, -0.5), 0.0));
    }
    return spread(from, to, sigma);
}

// Returns the light of each gun, averaged over an area of the picture around a position, in dots and lines.
vec3 picture_light(vec2 position, vec2 footprint) {
    vec2 from = position - footprint / 2.0;
    vec2 to = position + footprint / 2.0;
    float reach = u_sigma == 0.0 ? 0.5 : 3.0 * u_sigma;
    int first = max(int(floor(from.y - reach)), 0);
    int last = min(int(floor(to.y + reach)), textureSize(u_lines, 0).y - 1);
    vec3 light = vec3(0.0);
    for (int line = first; line <= last; line++) {
        float center = float(line) + 0.5;
        vec3 source = line_light(line, from.x * float(u_samples), to.x * float(u_samples));
        vec3 sigma = spot_size(source, u_sigma, u_blooming);
        light += source * line_spread(from.y - center, to.y - center, sigma);
    }
    return light / footprint.y;
}

// Returns the position in the picture, in dots and lines, of the raster at a position on the glass.
vec2 picture_position(vec2 on_glass) {
    vec2 size = vec2(textureSize(u_lines, 0)) / vec2(float(u_samples), 1.0);
    return (on_glass / u_glass * vec2(1.0, -1.0) + 0.5) * size;
}

void main() {
    vec2 point = ((gl_FragCoord.xy - u_origin) / u_size - 0.5) * 2.0 * u_edges;
    vec2 on_glass = glass(point);
    // The area of the picture that a pixel covers, which the light is averaged over so that it does not alias. It is
    // at least a twentieth of a line high, below which the spread of the spot is imprecise in single precision.
    vec2 center = picture_position(on_glass);
    vec2 footprint = max(fwidth(center), vec2(1e-3, 0.05));

    vec3 light = picture_light(center, footprint);
    vec3 color = clamp(u_phosphors * light, 0.0, 1.0);
    // The interface draws in the sRGB space without converting colors (IEC 61966-2-1).
    vec3 encoded = mix(12.92 * color, 1.055 * pow(color, vec3(1.0 / 2.4)) - 0.055, step(0.0031308, color));
    f_color = vec4(encoded, 1.0);
}
