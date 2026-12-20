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
// The radius of the faceplate, and the distance from the eye of the viewer to it, in millimeters. A radius of 0 is a
// flat faceplate.
uniform float u_radius;
uniform float u_distance;

// The standard deviation of the spot in lines at the largest current of the beam, or 0 for lines that fill the space
// between them, and the exponent of the power law that relates its size to the current.
uniform float u_sigma;
uniform float u_blooming;

// Whether the beams of the guns meet, and otherwise the position of the beam of each gun relative to the raster, in
// millimeters, at the center of the screen and at its corners.
uniform bool u_converged;
uniform vec2 u_center_offsets[3];
uniform vec2 u_corner_offsets[3];

// The kind of mask (see `MaskKind`), 0 for none, its pitch in millimeters, and the fraction of the screen that each
// color covers. The other values give the proportions of the phosphors (see `Mask`).
uniform int u_mask;
uniform float u_pitch;
uniform float u_coverage;
uniform float u_fill;
uniform float u_slot_height;

// The light that the glass returns to each cell of the screen, and the fraction of the light of a large area that it
// adds to it, or 0 where there is no halation (see `Faceplate`).
uniform sampler2D u_halation;
uniform float u_halation_total;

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

// Returns the phosphor at a position on the glass, as 1 for its color and 0 for the others, or 0 for all three where
// there is none.
vec3 phosphor(vec2 position) {
    vec3 color = vec3(0.0);
    if (u_mask == 1) {
        // The dots are on a triangular lattice with horizontal rows, where each dot has neighbors of the two other
        // colors. The nearest dot is the nearest one of the row above or of the row below.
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
        color[index] = nearest < u_fill * spacing / 2.0 ? 1.0 : 0.0;
    } else if (u_mask == 2) {
        // The stripes of a triad are red, green and blue from the left. The slots of a triad are offset by half a slot
        // from those of the next one.
        float stripe = u_pitch / 3.0;
        float column = floor(position.x / stripe);
        float height = mod(position.y + mod(floor(column / 3.0), 2.0) * u_pitch / 2.0, u_pitch);
        bool is_lit = abs(position.x - (column + 0.5) * stripe) < u_fill * stripe / 2.0
            && height < u_slot_height * u_pitch;
        color[int(mod(column, 3.0))] = is_lit ? 1.0 : 0.0;
    }
    return color;
}

// Returns how much more or less light each color has than on average through the mask, over the area of a pixel on the
// glass. A mask that is too fine for the pixels of the host cannot be seen without aliasing, so it fades away.
vec3 mask(vec2 position, vec2 pixel) {
    if (u_mask == 0) {
        return vec3(1.0);
    }
    const int SAMPLES = 4;
    vec3 coverage = vec3(0.0);
    for (int x = 0; x < SAMPLES; x++) {
        for (int y = 0; y < SAMPLES; y++) {
            vec2 offset = (vec2(float(x), float(y)) + 0.5) / float(SAMPLES) - 0.5;
            coverage += phosphor(position + offset * pixel);
        }
    }
    coverage /= float(SAMPLES * SAMPLES) * u_coverage;
    // Three pixels per triad are needed to show its colors.
    float visibility = smoothstep(0.5, 0.33, max(pixel.x, pixel.y) / u_pitch);
    return mix(vec3(1.0), coverage, visibility);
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
