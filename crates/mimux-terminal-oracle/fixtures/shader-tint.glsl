// Invented oracle fixture: tints the terminal blue while keeping its alpha.

void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec4 terminal = texture(iChannel0, fragCoord / iResolution.xy);
    fragColor = vec4(terminal.rgb * vec3(0.6, 0.7, 1.0), terminal.a);
}
