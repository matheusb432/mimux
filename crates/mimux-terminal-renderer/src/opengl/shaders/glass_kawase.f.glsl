#version 430 core
// Mimux's glass blur: one Kawase pass over a pane's quarter-size copy. Each texel averages
// four bilinear taps placed diagonally `offset` texels beyond its neighbors, so the taps also
// average the texels between them; passes with growing offsets widen the blur.

layout(binding = 0) uniform sampler2D source;
uniform float offset;

layout(location = 0) out vec4 out_FragColor;

void main() {
    vec2 texel = 1.0 / vec2(textureSize(source, 0));
    vec2 uv = gl_FragCoord.xy * texel;
    vec2 reach = (offset + 0.5) * texel;
    out_FragColor = 0.25 * (
        texture(source, uv + vec2(-reach.x, -reach.y)) +
        texture(source, uv + vec2(reach.x, -reach.y)) +
        texture(source, uv + vec2(-reach.x, reach.y)) +
        texture(source, uv + reach)
    );
}
