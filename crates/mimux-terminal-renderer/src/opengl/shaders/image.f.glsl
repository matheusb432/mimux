// Copied from Ghostty 1.4.0's src/renderer/shaders/glsl/image.f.glsl.
// Copyright (c) 2024 Mitchell Hashimoto, Ghostty contributors. MIT License; see
// LICENSE-GHOSTTY in the mimux-terminal-renderer crate.
// Mimux prepends common.glsl in place of Ghostty's `#include "common.glsl"`.

layout(binding = 0) uniform sampler2D image;

in vec2 tex_coord;

layout(location = 0) out vec4 out_FragColor;

void main() {
    bool use_linear_blending = (bools & USE_LINEAR_BLENDING) != 0;

    vec4 rgba = texture(image, tex_coord);

    if (!use_linear_blending) {
        rgba = unlinearize(rgba);
    }

    rgba.rgb *= vec3(rgba.a);

    out_FragColor = rgba;
}
