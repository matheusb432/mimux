// Invented oracle fixture: paints the color uniforms. The lower half holds the 256 palette
// entries as 32 by 8 tiles; the upper right quarter holds stripes of the background,
// foreground, cursor, cursor text, and both selection uniforms; the rest shows the terminal.

vec3 paletteTile(vec2 uv) {
    int column = int(uv.x * 32.0);
    int row = int(uv.y * 2.0 * 8.0);
    return iPalette[row * 32 + column];
}

vec3 colorStripe(float x) {
    int stripe = int(x * 6.0);
    if (stripe == 0) return iBackgroundColor;
    if (stripe == 1) return iForegroundColor;
    if (stripe == 2) return iCursorColor;
    if (stripe == 3) return iCursorText;
    if (stripe == 4) return iSelectionForegroundColor;
    return iSelectionBackgroundColor;
}

void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = fragCoord / iResolution.xy;
    if (uv.y < 0.5) {
        fragColor = vec4(paletteTile(uv), 1.0);
    } else if (uv.x >= 0.75) {
        fragColor = vec4(colorStripe((uv.x - 0.75) * 4.0), 1.0);
    } else {
        fragColor = texture2D(iChannel0, uv);
    }
}
