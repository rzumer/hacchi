// Spreads the light of each line horizontally, by the width of the beam spot. The light of each sample is spread by
// a spot whose size depends on the current of the beam that lit it, which is in proportion to the light that the
// phosphors emitted then. The light that is left later keeps that size.

struct Uniforms {
    // The standard deviation of the spot in samples, at the largest current of the beam.
    sigma: f32,
    // The exponent of the power law that relates the size of the spot to the current of the beam (see `Spot`).
    blooming: f32,
}

@group(0) @binding(0) var<uniform> u: Uniforms;
// The light of each phosphor when it was last struck, and the light that it emits now, with several samples per dot.
@group(0) @binding(1) var u_struck: texture_2d<f32>;
@group(0) @binding(2) var u_emitted: texture_2d<f32>;

struct Output {
    // The light of the line.
    @location(0) light: vec4f,
    // The size of the spots that this light comes from, relative to that of the largest current, multiplied by it.
    @location(1) spot: vec4f,
}

@fragment
fn main(@builtin(position) fragment: vec4f) -> Output {
    let position = vec2i(fragment.xy);
    let width = i32(textureDimensions(u_struck).x);
    let radius = i32(ceil(3.0 * u.sigma));
    var light = vec3f(0.0);
    var spot = vec3f(0.0);
    for (var offset = -radius; offset <= radius; offset++) {
        let x = position.x - offset;
        if (x < 0 || x >= width) {
            continue;
        }
        let sample_position = vec2i(x, position.y);
        // The current is taken to be a sixth of the largest one at least.
        let size = pow(max(textureLoad(u_struck, sample_position, 0).rgb, vec3f(1.0 / 6.0)), vec3f(u.blooming));
        let source = textureLoad(u_emitted, sample_position, 0).rgb
            * spread(f32(offset) - 0.5, f32(offset) + 0.5, u.sigma * size);
        light += source;
        spot += source * size;
    }
    return Output(vec4f(light, 1.0), vec4f(spot, 1.0));
}
