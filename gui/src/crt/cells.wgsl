// Averages the light of the lines over cells of the screen, of which the target has one texel each, in the same order
// as the lines.

struct Uniforms {
    // The number of cells across the screen and down it.
    cells: vec2f,
}

@group(0) @binding(0) var<uniform> u: Uniforms;
// The light of each line, spread horizontally, with several samples per dot.
@group(0) @binding(1) var u_lines: texture_2d<f32>;

@fragment
fn main(@builtin(position) fragment: vec4f) -> @location(0) vec4f {
    let cell = vec2i(fragment.xy);
    // The area of the cell, in samples and lines. Those on its edges count for the part of them that is in it, so that
    // the cells have the same light as the lines in total.
    let size = vec2f(textureDimensions(u_lines)) / u.cells;
    let low = vec2f(cell) * size;
    let high = low + size;
    var light = vec3f(0.0);
    for (var y = floor(low.y); y < high.y; y += 1.0) {
        for (var x = floor(low.x); x < high.x; x += 1.0) {
            let position = vec2f(x, y);
            let overlap = min(position + 1.0, high) - max(position, low);
            light += overlap.x * overlap.y * textureLoad(u_lines, vec2i(position), 0).rgb;
        }
    }
    return vec4f(light / (size.x * size.y), 1.0);
}
