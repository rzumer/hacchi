// Draws the light of the screen in a floating-point texture, relative to that of white areas.

@fragment
fn main(@builtin(position) fragment: vec4f) -> @location(0) vec4f {
    return vec4f(screen_light(fragment) / u.white, 1.0);
}
