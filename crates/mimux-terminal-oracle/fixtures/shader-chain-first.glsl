// Invented oracle fixture, first of two: inverts the red channel of the terminal and shows its
// left half mirrored in the right half, so the second shader's input differs from the terminal.

#define MIRROR_FROM 0.5

vec2 mirrored(vec2 uv) {
    return vec2(uv.x > MIRROR_FROM ? 1.0 - uv.x : uv.x, uv.y);
}

void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec4 terminal = texture2D(iChannel0, mirrored(fragCoord / iResolution.xy));
    fragColor = vec4(1.0 - terminal.r, terminal.g, terminal.b, terminal.a);
}
