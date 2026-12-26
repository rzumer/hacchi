// Draws the screen in the sRGB space, as the interface does, where light cannot be brighter than 1.

@fragment
fn main(@builtin(position) fragment: vec4f) -> @location(0) vec4f {
    let color = clamp(screen_light(fragment), vec3f(0.0), vec3f(1.0));
    // The interface draws in the sRGB space without converting colors (IEC 61966-2-1).
    let encoded = mix(12.92 * color, 1.055 * pow(color, vec3f(1.0 / 2.4)) - 0.055, step(vec3f(0.0031308), color));
    // The interface keeps 8 bits per channel, whose steps show in the faint gradients of the light that the glass
    // returns and of the light that the phosphors keep. The noise that hides them is limited to half a step on black
    // and on white, which it would otherwise change, as it could only do so in one direction.
    let strength = min(vec3f(1.0), 0.5 + 255.0 * min(encoded, 1.0 - encoded));
    return vec4f(encoded + noise(vec2u(fragment.xy)) * strength / 255.0, 1.0);
}
