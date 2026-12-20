// Draws the light that the glass returns to each cell of the screen, by summing the light of the cells around it with
// the weights of the kernel of the faceplate (see `Faceplate::kernel`).

// The light of the screen averaged over each cell.
uniform sampler2D u_cells;
// The light that each cell sends back to the one at the center, and the number of cells on each side of the center.
uniform sampler2D u_kernel;
uniform vec2 u_radius;

OUTPUT(0) out vec4 f_light;

void main() {
    ivec2 cell = ivec2(gl_FragCoord.xy);
    ivec2 size = textureSize(u_cells, 0);
    ivec2 radius = ivec2(u_radius);
    vec3 light = vec3(0.0);
    for (int y = max(cell.y - radius.y, 0); y <= min(cell.y + radius.y, size.y - 1); y++) {
        for (int x = max(cell.x - radius.x, 0); x <= min(cell.x + radius.x, size.x - 1); x++) {
            ivec2 source = ivec2(x, y);
            float weight = texelFetch(u_kernel, source - cell + radius, 0).r;
            light += weight * texelFetch(u_cells, source, 0).rgb;
        }
    }
    f_light = vec4(light, 1.0);
}
