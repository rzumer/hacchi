// Averages the light of the lines over cells of the screen, of which the target has one texel each, in the same order
// as the lines.

// The light of each line, spread horizontally, with several samples per dot.
uniform sampler2D u_lines;
// The number of cells across the screen and down it.
uniform vec2 u_cells;

OUTPUT(0) out vec4 f_light;

void main() {
    ivec2 cell = ivec2(gl_FragCoord.xy);
    // The samples and lines whose centers are in the cell.
    vec2 size = vec2(textureSize(u_lines, 0)) / u_cells;
    ivec2 first = ivec2(ceil(vec2(cell) * size - 0.5));
    ivec2 last = ivec2(ceil(vec2(cell + 1) * size - 0.5)) - 1;
    vec3 light = vec3(0.0);
    for (int y = first.y; y <= last.y; y++) {
        for (int x = first.x; x <= last.x; x++) {
            light += texelFetch(u_lines, ivec2(x, y), 0).rgb;
        }
    }
    ivec2 count = last - first + 1;
    f_light = vec4(light / float(count.x * count.y), 1.0);
}
