// Draws the screen of the tube as it is seen from the front: the light of the lines, spread vertically between them by
// the beam spot, on the glass of the tube, through the mask.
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
// The radius of the faceplate, and the distance from the eye of the viewer to it, in millimeters.
uniform float u_radius;
uniform float u_distance;

// The standard deviation of the spot in lines at the largest current of the beam, and the exponent of the power law that
// relates its size to the current.
uniform float u_sigma;
uniform float u_blooming;

// Whether the beams of the guns meet, and otherwise the position of the beam of each gun relative to the raster, in
// millimeters, at the center of the screen and at its corners.
uniform bool u_converged;
uniform vec2 u_center_offsets[3];
uniform vec2 u_corner_offsets[3];

// The kind of mask (see `MaskKind`), 0 for none, its pitch in millimeters, and the fraction of the screen that each
// color covers. The other values give the proportions of the phosphors, and the width of the penumbra of the shadows of
// the bridges between slots in millimeters (see `Mask`).
uniform int u_mask;
uniform float u_pitch;
uniform float u_coverage;
uniform float u_fill;
uniform float u_slot_height;
uniform float u_penumbra;

// The light that the glass returns to each cell of the screen, and the fraction of the light of a large area that it
// adds to it, or 0 where the host cannot draw it (see `Faceplate`).
uniform sampler2D u_halation;
uniform float u_halation_total;

// The color that each phosphor emits, in the linear sRGB space.
uniform mat3 u_phosphors;

out vec4 f_color;

// Returns the position on the glass that is seen through a point of the plane of the viewport, which touches the
// faceplate at its center. The viewer looks at the center of the faceplate, which is a sphere.
vec2 glass(vec2 point) {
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

// Returns how much of a square of the given side around a position on the glass the dot of phosphor that is nearest to
// it covers, for its color, and 0 for the others. The square is taken to be small next to the space between dots, so
// that only the nearest one matters, and its coverage is approximated by the distance from its center to the edge of
// the dot, over a side of the square.
vec3 dot_coverage(vec2 position, float side) {
    // The dots are on a triangular lattice with horizontal rows, where each dot has neighbors of the two other colors.
    // The nearest dot is the nearest one of the row above or of the row below.
    float spacing = u_pitch / sqrt(3.0);
    float row_height = spacing * sqrt(3.0) / 2.0;
    float nearest = 1e9;
    int index = 0;
    for (float row = floor(position.y / row_height); row <= floor(position.y / row_height) + 1.0; row++) {
        float column = floor((position.x - row * spacing / 2.0) / spacing + 0.5);
        float distance = length(position - vec2((column + row / 2.0) * spacing, row * row_height));
        if (distance < nearest) {
            nearest = distance;
            index = int(mod(column - row, 3.0));
        }
    }
    vec3 color = vec3(0.0);
    color[index] = clamp((u_fill * spacing / 2.0 - nearest) / side + 0.5, 0.0, 1.0);
    return color;
}

// Returns the integral, up to a distance past the edge of the shadow of a bridge in radii of the penumbra, of the
// fraction of a beam that reaches the screen there. The beam has a round cross section of uniform density in the
// deflection plane (Morrell et al., p. 36), and that fraction is the part of a disc on one side of a chord.
float penumbra_integral(float u) {
    const float PI = 3.14159265;
    if (u <= -1.0) {
        return 0.0;
    } else if (u >= 1.0) {
        return u;
    }
    // The fraction is F(u) = 1/2 + (u √(1 - u²) + asin u) / π, which is integrated from -1.
    float root = sqrt(max(1.0 - u * u, 0.0));
    return (u + 1.0) / 2.0 + (u * asin(u) + root - root * root * root / 3.0 - PI / 2.0) / PI;
}

// Returns the integral from `from` to `to` of the fraction of a beam that the slots of a column let reach the screen,
// whose shadows start at every multiple of the pitch after an offset. The pixel is less than a pitch high wherever
// the mask can be seen (see `mask`), so it receives light from at most three of them.
float slot_light(float from, float to, float offset) {
    float length = u_slot_height * u_pitch;
    float radius = u_penumbra / 2.0;
    float first = floor((from - offset - length - radius) / u_pitch);
    float light = 0.0;
    for (float slot = first; slot <= min(floor((to - offset + radius) / u_pitch), first + 2.0); slot++) {
        float start = offset + slot * u_pitch;
        float end = start + length;
        light += penumbra_integral((to - start) / radius) - penumbra_integral((from - start) / radius)
            - penumbra_integral((to - end) / radius) + penumbra_integral((from - end) / radius);
    }
    return light * radius;
}

// Returns how much of the area of a pixel on the glass, around a position, the slots of each color light. The stripes
// of a triad are red, green and blue from the left. The slots of a triad are offset by half a slot from those of the
// next one. The stripes are continuous, and only the shadows of the bridges between the slots cut them (Morrell et
// al., fig. 4.10), so the area is that of their overlaps with the pixel across, times the light of the slots down,
// which has no steps where their edges cross it.
vec3 slot_coverage(vec2 position, vec2 pixel) {
    float stripe = u_pitch / 3.0;
    vec2 from = position - pixel / 2.0;
    vec2 to = position + pixel / 2.0;
    vec3 coverage = vec3(0.0);
    // The mask fades away before a pixel spans more than a few triads (see `mask`).
    int first = int(floor(from.x / stripe));
    int last = min(int(floor(to.x / stripe)), first + 11);
    for (int column = first; column <= last; column++) {
        float center = (float(column) + 0.5) * stripe;
        float half_width = u_fill * stripe / 2.0;
        float across = max(min(to.x, center + half_width) - max(from.x, center - half_width), 0.0);
        if (across > 0.0) {
            float offset = -mod(floor(float(column) / 3.0), 2.0) * u_pitch / 2.0;
            coverage[int(mod(float(column), 3.0))] += across * slot_light(from.y, to.y, offset);
        }
    }
    return coverage / (pixel.x * pixel.y);
}

// Returns how much more or less light each color has than on average through the mask, over the area of a pixel on the
// glass. A mask that is too fine for the pixels of the host cannot be seen without aliasing, so it fades away.
vec3 mask(vec2 position, vec2 pixel) {
    vec3 coverage;
    if (u_mask == 1) {
        // The dots are averaged over 4x4 squares of the pixel, each of which takes its share of the edge of a dot.
        const int SAMPLES = 4;
        coverage = vec3(0.0);
        for (int x = 0; x < SAMPLES; x++) {
            for (int y = 0; y < SAMPLES; y++) {
                vec2 offset = (vec2(float(x), float(y)) + 0.5) / float(SAMPLES) - 0.5;
                coverage += dot_coverage(position + offset * pixel, max(pixel.x, pixel.y) / float(SAMPLES));
            }
        }
        coverage /= float(SAMPLES * SAMPLES);
    } else if (u_mask == 2) {
        coverage = slot_coverage(position, pixel);
    } else {
        return vec3(1.0);
    }
    // Three pixels per triad are needed to show its colors.
    float visibility = smoothstep(0.5, 0.33, max(pixel.x, pixel.y) / u_pitch);
    return mix(vec3(1.0), coverage / u_coverage, visibility);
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

// Returns the light of each gun, averaged over an area of the picture around a position, in dots and lines.
vec3 picture_light(vec2 position, vec2 footprint) {
    vec2 from = position - footprint / 2.0;
    vec2 to = position + footprint / 2.0;
    float reach = 3.0 * u_sigma;
    int first = max(int(floor(from.y - reach)), 0);
    int last = min(int(floor(to.y + reach)), textureSize(u_lines, 0).y - 1);
    vec3 light = vec3(0.0);
    for (int line = first; line <= last; line++) {
        float center = float(line) + 0.5;
        vec3 source = line_light(line, from.x * float(u_samples), to.x * float(u_samples));
        vec3 sigma = spot_size(source, u_sigma, u_blooming);
        light += source * spread(from.y - center, to.y - center, sigma);
    }
    return light / footprint.y;
}

// Returns the light of a texture at a position, from its texels around it, weighted by a cubic B-spline, so that the
// light of the coarse cells of the halation changes smoothly across them, without the kinks of linear interpolation.
// The 16 texels are read with 4 bilinear samples, each placed where it blends two pairs of them in the right proportions
// (M. Sigg and M. Hadwiger, "Fast Third-Order Texture Filtering", GPU Gems 2, 2005, chapter 20).
vec3 smooth_texture(sampler2D sampler, vec2 position) {
    vec2 size = vec2(textureSize(sampler, 0));
    vec2 texel = position * size - 0.5;
    vec2 index = floor(texel);
    vec2 f = texel - index;
    vec2 w0 = (1.0 - f) * (1.0 - f) * (1.0 - f) / 6.0;
    vec2 w1 = (4.0 - 6.0 * f * f + 3.0 * f * f * f) / 6.0;
    vec2 w2 = (1.0 + 3.0 * f + 3.0 * f * f - 3.0 * f * f * f) / 6.0;
    vec2 w3 = f * f * f / 6.0;
    vec2 g0 = w0 + w1;
    vec2 g1 = w2 + w3;
    vec2 h0 = (index - 0.5 + w1 / g0) / size;
    vec2 h1 = (index + 1.5 + w3 / g1) / size;
    return g0.y * (g0.x * texture(sampler, vec2(h0.x, h0.y)).rgb + g1.x * texture(sampler, vec2(h1.x, h0.y)).rgb)
        + g1.y * (g0.x * texture(sampler, vec2(h0.x, h1.y)).rgb + g1.x * texture(sampler, vec2(h1.x, h1.y)).rgb);
}

// Returns a number from 0 to 1 that looks random, for a pixel (C. Wellons, "Prospecting for Hash Functions", 2018,
// lowbias32).
float hash(uvec2 pixel) {
    uint h = pixel.x * 0x9E3779B9u ^ pixel.y;
    h ^= h >> 16;
    h *= 0x7FEB352Du;
    h ^= h >> 15;
    h *= 0x846CA68Bu;
    h ^= h >> 16;
    return float(h) / 4294967295.0;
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

    vec3 light;
    if (u_converged) {
        light = picture_light(center, footprint);
    } else {
        // The offsets go from their values at the center to those at the corners with the square of the distance.
        vec2 relative = on_glass / (u_glass / 2.0);
        float corner = dot(relative, relative) / 2.0;
        for (int gun = 0; gun < 3; gun++) {
            vec2 offset = mix(u_center_offsets[gun], u_corner_offsets[gun], corner);
            light[gun] = picture_light(picture_position(on_glass - offset), footprint)[gun];
        }
    }

    light *= mask(on_glass, fwidth(on_glass));
    if (u_halation_total > 0.0) {
        // The phosphors send back the light that the glass returns to them whatever their color, so it does not go
        // through the mask. The light of a large area already includes what the glass adds to it.
        vec2 size = vec2(textureSize(u_lines, 0)) / vec2(float(u_samples), 1.0);
        light = (light + smooth_texture(u_halation, center / size)) / (1.0 + u_halation_total);
    }
    vec3 color = clamp(u_phosphors * light, 0.0, 1.0);
    // The interface draws in the sRGB space without converting colors (IEC 61966-2-1).
    vec3 encoded = mix(12.92 * color, 1.055 * pow(color, vec3(1.0 / 2.4)) - 0.055, step(0.0031308, color));
    // The interface keeps 8 bits per channel, whose steps show in the faint gradients of the light that the glass
    // returns and of the light that the phosphors keep. Noise of one step, whose distribution is triangular, hides them
    // without changing the average color.
    uvec2 pixel = uvec2(gl_FragCoord.xy);
    float noise = hash(pixel) + hash(pixel + uvec2(7919u, 104729u)) - 1.0;
    f_color = vec4(encoded + noise / 255.0, 1.0);
}
