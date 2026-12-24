// A triangle that covers the viewport, whose corners are made from the index of each vertex: (-1, -1), (3, -1) and
// (-1, 3).
@vertex
fn triangle(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    let corner = vec2f(f32((index & 1u) << 2u), f32((index & 2u) << 1u)) - 1.0;
    return vec4f(corner, 0.0, 1.0);
}
