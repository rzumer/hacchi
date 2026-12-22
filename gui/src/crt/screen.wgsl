// Draws the screen of the tube as it is seen from the front: the light of the lines, spread vertically between them by
// the beam spot, on the glass of the tube, through the mask.
//
// Positions on the screen are in millimeters from its center, with y upward. Those on the glass are measured along
// its surface. Positions in the picture are in dots from its left edge and in lines from its top edge.

struct Uniforms {
    samples: i32,
    // The height of the window, the lower left corner of the viewport from that of the window, and its size, in pixels.
    height: f32,
    origin: vec2f,
    size: vec2f,

    // The size of the area of the glass that the picture covers, in millimeters.
    glass: vec2f,
    // The distances from the center of the plane of the viewport at which the edges of the picture are seen, in
    // millimeters (see `edges`).
    edges: vec2f,
    // The radius of the faceplate, and the distance from the eye of the viewer to it, in millimeters.
    radius: f32,
    distance: f32,

    // The standard deviation of the spot in lines at the largest current of the beam, and the exponent of the power law
    // that relates its size to the current.
    sigma: f32,
    blooming: f32,

    // Whether the beams of the guns meet, and otherwise the position of the beam of each gun relative to the raster, in
    // millimeters, at the center of the screen (x and y) and at its corners (z and w).
    converged: u32,
    offsets: array<vec4f, 3>,

    // The kind of mask (see `MaskKind`), 0 for none, its pitch in millimeters, and the fraction of the screen that each
    // color covers. The other values give the proportions of the phosphors, and the width of the penumbra of the
    // shadows of the bridges between slots in millimeters (see `Mask`).
    mask: i32,
    pitch: f32,
    coverage: f32,
    fill: f32,
    slot_height: f32,
    penumbra: f32,

    // The fraction of the light of a large area that the glass adds to it (see `Faceplate`).
    halation_total: f32,

    // The color that each phosphor emits, in the linear sRGB space.
    phosphors: mat3x3f,
}

@group(0) @binding(0) var<uniform> u: Uniforms;
// The light of each line, spread horizontally, with several samples per dot.
@group(0) @binding(1) var u_lines: texture_2d<f32>;
// The light that the glass returns to each cell of the screen.
@group(0) @binding(2) var u_halation: texture_2d<f32>;
@group(0) @binding(3) var u_linear: sampler;

// Returns the position on the glass that is seen through a point of the plane of the viewport, which touches the
// faceplate at its center. The viewer looks at the center of the faceplate, which is a sphere.
fn glass(point: vec2f) -> vec2f {
    // The ray from the eye through the point meets the sphere, whose center is behind the plane, where
    // |eye + t * (point - eye) - center|² = radius², with the eye at z = distance and the center at z = -radius.
    let a = dot(point, point) + u.distance * u.distance;
    let b = -2.0 * u.distance * (u.distance + u.radius);
    let c = u.distance * (u.distance + 2.0 * u.radius);
    let t = (-b - sqrt(b * b - 4.0 * a * c)) / (2.0 * a);
    let hit = vec3f(t * point, u.distance * (1.0 - t));
    // The angles from the center of the sphere, along both axes, give the distances along the glass.
    return u.radius * atan2(hit.xy, vec2f(hit.z + u.radius));
}

// Returns the remainder of a floored division, which has the sign of the divisor.
fn modulo(a: f32, b: f32) -> f32 {
    return a - b * floor(a / b);
}

// Returns a vector whose component at the given index is 1, and whose others are 0. Direct3D cannot write to the
// component of a vector at an index that is not constant.
fn unit_vector(index: i32) -> vec3f {
    return vec3f(vec3i(0, 1, 2) == vec3i(index));
}

// Returns how much of a square of the given side around a position on the glass the dot of phosphor that is nearest to
// it covers, for its color, and 0 for the others. The square is taken to be small next to the space between dots, so
// that only the nearest one matters, and its coverage is approximated by the distance from its center to the edge of
// the dot, over a side of the square.
fn dot_coverage(position: vec2f, side: f32) -> vec3f {
    // The dots are on a triangular lattice with horizontal rows, where each dot has neighbors of the two other colors.
    // The nearest dot is the nearest one of the row above or of the row below.
    let spacing = u.pitch / sqrt(3.0);
    let row_height = spacing * sqrt(3.0) / 2.0;
    var nearest = 1e9;
    var index = 0;
    for (var row = floor(position.y / row_height); row <= floor(position.y / row_height) + 1.0; row += 1.0) {
        let column = floor((position.x - row * spacing / 2.0) / spacing + 0.5);
        let distance = length(position - vec2f((column + row / 2.0) * spacing, row * row_height));
        if (distance < nearest) {
            nearest = distance;
            index = i32(modulo(column - row, 3.0));
        }
    }
    return unit_vector(index) * clamp((u.fill * spacing / 2.0 - nearest) / side + 0.5, 0.0, 1.0);
}

// Returns the integral, up to a distance past the edge of the shadow of a bridge in radii of the penumbra, of the
// fraction of a beam that reaches the screen there. The beam has a round cross section of uniform density in the
// deflection plane (Morrell et al., p. 36), and that fraction is the part of a disc on one side of a chord.
fn penumbra_integral(u: f32) -> f32 {
    const PI = 3.14159265;
    if (u <= -1.0) {
        return 0.0;
    } else if (u >= 1.0) {
        return u;
    }
    // The fraction is F(u) = 1/2 + (u √(1 - u²) + asin u) / π, which is integrated from -1.
    let root = sqrt(max(1.0 - u * u, 0.0));
    return (u + 1.0) / 2.0 + (u * asin(u) + root - root * root * root / 3.0 - PI / 2.0) / PI;
}

// Returns the integral from `low` to `high` of the fraction of a beam that the slots of a column let reach the screen,
// whose shadows start at every multiple of the pitch after an offset. The pixel is less than a pitch high wherever
// the mask can be seen (see `mask`), so it receives light from at most three of them.
fn slot_light(low: f32, high: f32, offset: f32) -> f32 {
    let length = u.slot_height * u.pitch;
    let radius = u.penumbra / 2.0;
    let first = floor((low - offset - length - radius) / u.pitch);
    var light = 0.0;
    for (var slot = first; slot <= min(floor((high - offset + radius) / u.pitch), first + 2.0); slot += 1.0) {
        let start = offset + slot * u.pitch;
        let end = start + length;
        light += penumbra_integral((high - start) / radius) - penumbra_integral((low - start) / radius)
            - penumbra_integral((high - end) / radius) + penumbra_integral((low - end) / radius);
    }
    return light * radius;
}

// Returns how much of the area of a pixel on the glass, around a position, the slots of each color light. The stripes
// of a triad are red, green and blue from the left. The slots of a triad are offset by half a slot from those of the
// next one. The stripes are continuous, and only the shadows of the bridges between the slots cut them (Morrell et
// al., fig. 4.10), so the area is that of their overlaps with the pixel across, times the light of the slots down,
// which has no steps where their edges cross it.
fn slot_coverage(position: vec2f, pixel: vec2f) -> vec3f {
    let stripe = u.pitch / 3.0;
    let low = position - pixel / 2.0;
    let high = position + pixel / 2.0;
    var coverage = vec3f(0.0);
    // The mask fades away before a pixel spans more than a few triads (see `mask`).
    let first = i32(floor(low.x / stripe));
    let last = min(i32(floor(high.x / stripe)), first + 11);
    for (var column = first; column <= last; column++) {
        let center = (f32(column) + 0.5) * stripe;
        let half_width = u.fill * stripe / 2.0;
        let across = max(min(high.x, center + half_width) - max(low.x, center - half_width), 0.0);
        if (across > 0.0) {
            let offset = -modulo(floor(f32(column) / 3.0), 2.0) * u.pitch / 2.0;
            coverage += unit_vector(i32(modulo(f32(column), 3.0))) * across * slot_light(low.y, high.y, offset);
        }
    }
    return coverage / (pixel.x * pixel.y);
}

// Returns how much more or less light each color has than on average through the mask, over the area of a pixel on the
// glass. A mask that is too fine for the pixels of the host cannot be seen without aliasing, so it fades away.
fn mask(position: vec2f, pixel: vec2f) -> vec3f {
    var coverage = vec3f(0.0);
    if (u.mask == 1) {
        // The dots are averaged over 4x4 squares of the pixel, each of which takes its share of the edge of a dot.
        const SAMPLES = 4;
        for (var x = 0; x < SAMPLES; x++) {
            for (var y = 0; y < SAMPLES; y++) {
                let offset = (vec2f(f32(x), f32(y)) + 0.5) / f32(SAMPLES) - 0.5;
                coverage += dot_coverage(position + offset * pixel, max(pixel.x, pixel.y) / f32(SAMPLES));
            }
        }
        coverage /= f32(SAMPLES * SAMPLES);
    } else if (u.mask == 2) {
        coverage = slot_coverage(position, pixel);
    } else {
        return vec3f(1.0);
    }
    // Three pixels per triad are needed to show its colors.
    let visibility = 1.0 - smoothstep(0.33, 0.5, max(pixel.x, pixel.y) / u.pitch);
    return mix(vec3f(1.0), coverage / u.coverage, visibility);
}

// Returns the light of each gun, averaged over a range of samples of a line.
fn line_light(line: i32, low: f32, high: f32) -> vec3f {
    let size = vec2f(textureDimensions(u_lines));
    var light = vec3f(0.0);
    // Each tap blends two samples, so that taps that are 2 samples apart cover them all.
    let taps = i32(clamp(ceil((high - low) / 2.0), 1.0, 8.0));
    for (var tap = 0; tap < taps; tap++) {
        let x = mix(low, high, (f32(tap) + 0.5) / f32(taps));
        if (x >= 0.0 && x < size.x) {
            light += textureSampleLevel(u_lines, u_linear, vec2f(x, f32(line) + 0.5) / size, 0.0).rgb;
        }
    }
    return light / f32(taps);
}

// Returns the light of each gun, averaged over an area of the picture around a position, in dots and lines.
fn picture_light(position: vec2f, footprint: vec2f) -> vec3f {
    let low = position - footprint / 2.0;
    let high = position + footprint / 2.0;
    let reach = 3.0 * u.sigma;
    let first = max(i32(floor(low.y - reach)), 0);
    let last = min(i32(floor(high.y + reach)), i32(textureDimensions(u_lines).y) - 1);
    var light = vec3f(0.0);
    for (var line = first; line <= last; line++) {
        let center = f32(line) + 0.5;
        let source = line_light(line, low.x * f32(u.samples), high.x * f32(u.samples));
        let sigma = spot_size(source, u.sigma, u.blooming);
        light += source * spread(low.y - center, high.y - center, sigma);
    }
    return light / footprint.y;
}

// Returns the light of the halation at a position, from its texels around it, weighted by a cubic B-spline, so that the
// light of its coarse cells changes smoothly across them, without the kinks of linear interpolation. The 16 texels are
// read with 4 bilinear samples, each placed where it blends two pairs of them in the right proportions (M. Sigg and M.
// Hadwiger, "Fast Third-Order Texture Filtering", GPU Gems 2, 2005, chapter 20).
fn smooth_halation(position: vec2f) -> vec3f {
    let size = vec2f(textureDimensions(u_halation));
    let texel = position * size - 0.5;
    let index = floor(texel);
    let f = texel - index;
    let w0 = (1.0 - f) * (1.0 - f) * (1.0 - f) / 6.0;
    let w1 = (4.0 - 6.0 * f * f + 3.0 * f * f * f) / 6.0;
    let w2 = (1.0 + 3.0 * f + 3.0 * f * f - 3.0 * f * f * f) / 6.0;
    let w3 = f * f * f / 6.0;
    let g0 = w0 + w1;
    let g1 = w2 + w3;
    let h0 = (index - 0.5 + w1 / g0) / size;
    let h1 = (index + 1.5 + w3 / g1) / size;
    return g0.y * (g0.x * textureSampleLevel(u_halation, u_linear, vec2f(h0.x, h0.y), 0.0).rgb
            + g1.x * textureSampleLevel(u_halation, u_linear, vec2f(h1.x, h0.y), 0.0).rgb)
        + g1.y * (g0.x * textureSampleLevel(u_halation, u_linear, vec2f(h0.x, h1.y), 0.0).rgb
            + g1.x * textureSampleLevel(u_halation, u_linear, vec2f(h1.x, h1.y), 0.0).rgb);
}

// Returns a number from 0 to 1 that looks random, for a pixel (C. Wellons, "Prospecting for Hash Functions", 2018,
// lowbias32).
fn hash(pixel: vec2u) -> f32 {
    var h = (pixel.x * 0x9E3779B9u) ^ pixel.y;
    h ^= h >> 16u;
    h *= 0x7FEB352Du;
    h ^= h >> 15u;
    h *= 0x846CA68Bu;
    h ^= h >> 16u;
    return f32(h) / 4294967295.0;
}

// Returns the position in the picture, in dots and lines, of the raster at a position on the glass.
fn picture_position(on_glass: vec2f) -> vec2f {
    let size = vec2f(textureDimensions(u_lines)) / vec2f(f32(u.samples), 1.0);
    return (on_glass / u.glass * vec2f(1.0, -1.0) + 0.5) * size;
}

@fragment
fn main(@builtin(position) fragment: vec4f) -> @location(0) vec4f {
    // The rows of pixels are counted from the top of the window.
    let position = vec2f(fragment.x, u.height - fragment.y);
    let point = ((position - u.origin) / u.size - 0.5) * 2.0 * u.edges;
    let on_glass = glass(point);
    // The area of the picture that a pixel covers, which the light is averaged over so that it does not alias. It is
    // at least a twentieth of a line high, below which the spread of the spot is imprecise in single precision.
    let center = picture_position(on_glass);
    let footprint = max(fwidth(center), vec2f(1e-3, 0.05));

    var light = vec3f(0.0);
    if (u.converged != 0u) {
        light = picture_light(center, footprint);
    } else {
        // The offsets go from their values at the center to those at the corners with the square of the distance.
        let relative = on_glass / (u.glass / 2.0);
        let corner = dot(relative, relative) / 2.0;
        for (var gun = 0; gun < 3; gun++) {
            let offset = mix(u.offsets[gun].xy, u.offsets[gun].zw, corner);
            light += unit_vector(gun) * picture_light(picture_position(on_glass - offset), footprint);
        }
    }

    light *= mask(on_glass, fwidth(on_glass));
    // The phosphors send back the light that the glass returns to them whatever their color, so it does not go through
    // the mask. The light of a large area already includes what the glass adds to it.
    let size = vec2f(textureDimensions(u_lines)) / vec2f(f32(u.samples), 1.0);
    light = (light + smooth_halation(center / size)) / (1.0 + u.halation_total);
    let color = clamp(u.phosphors * light, vec3f(0.0), vec3f(1.0));
    // The interface draws in the sRGB space without converting colors (IEC 61966-2-1).
    let encoded = mix(12.92 * color, 1.055 * pow(color, vec3f(1.0 / 2.4)) - 0.055, step(vec3f(0.0031308), color));
    // The interface keeps 8 bits per channel, whose steps show in the faint gradients of the light that the glass
    // returns and of the light that the phosphors keep. Noise of one step, whose distribution is triangular, hides them
    // without changing the average color.
    let pixel = vec2u(position);
    let noise = hash(pixel) + hash(pixel + vec2u(7919u, 104729u)) - 1.0;
    return vec4f(encoded + noise / 255.0, 1.0);
}
