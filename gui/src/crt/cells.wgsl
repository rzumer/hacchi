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
    // The samples and lines whose centers are in the cell.
    let size = vec2f(textureDimensions(u_lines)) / u.cells;
    let first = vec2i(ceil(vec2f(cell) * size - 0.5));
    let last = vec2i(ceil(vec2f(cell + 1) * size - 0.5)) - 1;
    var light = vec3f(0.0);
    for (var y = first.y; y <= last.y; y++) {
        for (var x = first.x; x <= last.x; x++) {
            light += textureLoad(u_lines, vec2i(x, y), 0).rgb;
        }
    }
    let count = last - first + 1;
    return vec4f(light / f32(count.x * count.y), 1.0);
}
