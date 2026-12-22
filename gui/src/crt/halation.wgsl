// Draws the light that the glass returns to each cell of the screen, by summing the light of the cells around it with
// the weights of the kernel of the faceplate (see `Faceplate::kernel`).

struct Uniforms {
    // The number of cells of the kernel on each side of its center.
    radius: vec2i,
}

@group(0) @binding(0) var<uniform> u: Uniforms;
// The light of the screen averaged over each cell.
@group(0) @binding(1) var u_cells: texture_2d<f32>;
// The light that each cell sends back to the one at the center.
@group(0) @binding(2) var u_kernel: texture_2d<f32>;

@fragment
fn main(@builtin(position) fragment: vec4f) -> @location(0) vec4f {
    let cell = vec2i(fragment.xy);
    let size = vec2i(textureDimensions(u_cells));
    var light = vec3f(0.0);
    for (var y = max(cell.y - u.radius.y, 0); y <= min(cell.y + u.radius.y, size.y - 1); y++) {
        for (var x = max(cell.x - u.radius.x, 0); x <= min(cell.x + u.radius.x, size.x - 1); x++) {
            let source = vec2i(x, y);
            let weight = textureLoad(u_kernel, source - cell + u.radius, 0).r;
            light += weight * textureLoad(u_cells, source, 0).rgb;
        }
    }
    return vec4f(light, 1.0);
}
