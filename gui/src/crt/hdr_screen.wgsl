// Draws the light of the screen in a floating-point texture, where that of white areas is 1.

@fragment
fn main(@builtin(position) fragment: vec4f) -> @location(0) vec4f {
    return vec4f(screen_light(fragment), 1.0);
}
