// Invented oracle fixture: defines a helper but no mainImage, so it fails to link and,
// as in Ghostty, no custom shader runs at all.

vec3 unusedTint(vec3 color) {
    return color * vec3(1.0, 0.0, 0.0);
}
