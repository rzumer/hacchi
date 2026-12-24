// Draws the interface over the picture of the monitor, on a surface in the scRGB space, which is linear and where 1 is
// 80 cd/m².

struct Uniforms {
    // The value of the white of the interface.
    white: f32,
}

@group(0) @binding(0) var<uniform> u: Uniforms;
// The interface in the sRGB encoding, whose colors are multiplied by their opacity.
@group(0) @binding(1) var u_interface: texture_2d<f32>;
// The light of the picture, relative to the white of the interface.
@group(0) @binding(2) var u_picture: texture_2d<f32>;

@fragment
fn main(@builtin(position) fragment: vec4f) -> @location(0) vec4f {
    let pixel = vec2i(fragment.xy);
    let color = textureLoad(u_interface, pixel, 0);
    var picture = textureLoad(u_picture, pixel, 0).rgb;
    // The signal has 10 bits per channel, but the drivers of the panel may only have 8 (VESA, "Summary of DisplayHDR
    // Specs", version 1.2), whose steps show in the faint gradients of the halation. The noise is as strong as in SDR,
    // where it has the size of the steps of sRGB, but it leaves black as it is.
    let light = max(picture, vec3f(0.0));
    let steps = max(vec3f(1.0 / 12.92), 2.4 / 1.055 * pow(light, vec3f(1.4 / 2.4))) / 255.0;
    picture += noise(vec2u(pixel)) * min(steps, light);
    // The decoding of sRGB (IEC 61966-2-1).
    let encoded = color.rgb / max(color.a, 1.0 / 255.0);
    let linear = mix(encoded / 12.92, pow((encoded + 0.055) / 1.055, vec3f(2.4)), step(vec3f(0.04045), encoded));
    return vec4f(u.white * mix(picture, linear, color.a), 1.0);
}
