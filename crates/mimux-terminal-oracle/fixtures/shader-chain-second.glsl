// Invented oracle fixture, second of two: swaps the red and green channels of the first
// shader's output and darkens it toward the corners, so the order of the two shaders shows.

void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = fragCoord / iResolution.xy;
    vec4 previous = texture(iChannel0, uv);
    float shade = 1.0 - 0.6 * length(uv - 0.5);
    fragColor = vec4(previous.g * shade, previous.r * shade, previous.b * shade, previous.a);
}
