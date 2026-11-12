#version 430 core
// Mimux's glass composite: draws a blurred pane back over the frame, stretched from its
// quarter-size copy over the `source_size` pixels copied from `source_origin`, so each pixel shows
// the blur of what lay beneath it, at `saturation` and `brightness`, as CSS `saturate()` and
// `brightness()` scale it. Pixels outside the pane's rounded rectangle, centered on
// `shape_center` with corners rounded by `corner_radius`, keep the sharp picture. Colors stay
// premultiplied.

layout(binding = 0) uniform sampler2D blurred;
uniform vec2 source_origin;
uniform vec2 source_size;
uniform vec2 shape_center;
uniform vec2 shape_half_size;
uniform float corner_radius;
uniform float saturation;
uniform float brightness;

layout(location = 0) out vec4 out_FragColor;

void main() {
    // The viewport covers only the pane's rectangle, so a pixel lies outside the rounded one
    // only within a corner's square, beyond the circle rounding it.
    vec2 beyond_corner = abs(gl_FragCoord.xy - shape_center) - shape_half_size + corner_radius;
    if (length(max(beyond_corner, 0.0)) > corner_radius) {
        discard;
    }
    vec4 color = texture(blurred, (gl_FragCoord.xy - source_origin) / source_size);
    float luma = dot(color.rgb, vec3(0.2126, 0.7152, 0.0722));
    color.rgb = clamp(mix(vec3(luma), color.rgb, saturation) * brightness, 0.0, color.a);
    out_FragColor = color;
}
