// Invented oracle fixture: marks where the cursor uniforms place the cursor. The rectangle
// iCurrentCursor names is filled with the inverse of iCurrentCursorColor and ringed with the
// color itself, one-pixel lines through its left and top edges span the surface, and a band
// at the bottom shows iCurrentCursorStyle.

#define RING 3.0

void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec4 cursor = iCurrentCursor;
    vec2 lowerLeft = vec2(cursor.x, cursor.y - cursor.w);
    vec2 upperRight = vec2(cursor.x + cursor.z, cursor.y);
    fragColor = texture(iChannel0, fragCoord / iResolution.xy);

    // Pixel centers lie half a pixel inside the edges they follow.
    if (fragCoord.x - cursor.x == 0.5 || cursor.y - fragCoord.y == 0.5) {
        fragColor = vec4(0.0, 0.9, 0.9, 1.0);
    }
    bool inside = all(greaterThanEqual(fragCoord, lowerLeft)) && all(lessThan(fragCoord, upperRight));
    bool ring = all(greaterThanEqual(fragCoord, lowerLeft - RING))
        && all(lessThan(fragCoord, upperRight + RING));
    if (inside) {
        fragColor = vec4(1.0 - iCurrentCursorColor.rgb, 1.0);
    } else if (ring) {
        fragColor = vec4(iCurrentCursorColor.rgb, 1.0);
    }

    if (fragCoord.y < 6.0) {
        fragColor = vec4(float(iCurrentCursorStyle) / 4.0, 0.3, 0.6, 1.0);
    }
}
