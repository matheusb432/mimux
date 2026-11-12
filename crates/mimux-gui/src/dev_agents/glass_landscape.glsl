// Invented development shader for the Agents sidebar's glass scenes: a dusk landscape, a violet
// sky warming to amber at the horizon with clouds drifting across it, three ridges of hills, and
// a forest line, behind the terminal's text. Wherever the terminal shows its background, read
// from the surface's corner, the landscape shows instead. mimux-gui's cells blend linearly, so
// the gamma-encoded colors below are decoded before they are drawn.

float hash(vec2 point) {
    return fract(sin(dot(point, vec2(127.1, 311.7))) * 43758.5453);
}

float noise(vec2 point) {
    vec2 cell = floor(point);
    vec2 inside = fract(point);
    vec2 blend = inside * inside * (3.0 - 2.0 * inside);
    return mix(
        mix(hash(cell), hash(cell + vec2(1.0, 0.0)), blend.x),
        mix(hash(cell + vec2(0.0, 1.0)), hash(cell + vec2(1.0, 1.0)), blend.x),
        blend.y
    );
}

float clouds(vec2 point) {
    float sum = 0.0;
    float weight = 0.5;
    for (int octave = 0; octave < 4; octave++) {
        sum += weight * noise(point);
        point *= 2.03;
        weight *= 0.5;
    }
    return sum;
}

// The height of a ridge at `x`, from 0 at the bottom to 1 at the top.
float ridge(float x, float base, float height, float seed) {
    return base + height * (
        0.55 * sin(x * 2.1 + seed) +
        0.30 * sin(x * 4.7 + seed * 1.7) +
        0.15 * sin(x * 11.3 + seed * 2.3)
    );
}

vec3 landscape(vec2 uv, float aspect) {
    float x = uv.x * aspect;
    vec3 zenith = vec3(0.20, 0.14, 0.40);
    vec3 dusk = vec3(0.50, 0.30, 0.56);
    vec3 horizon = vec3(0.93, 0.58, 0.46);
    vec3 sky = mix(horizon, dusk, smoothstep(0.34, 0.62, uv.y));
    sky = mix(sky, zenith, smoothstep(0.62, 1.0, uv.y));
    float drift = iTime * 0.04;
    float cover = clouds(vec2(x * 1.6 + drift, uv.y * 5.0));
    float wisps = smoothstep(0.48, 0.78, cover) * smoothstep(0.42, 0.75, uv.y);
    sky = mix(sky, vec3(0.70, 0.60, 0.80), wisps * 0.5);

    vec3 color = sky;
    float far = ridge(x, 0.40, 0.05, 1.0);
    color = mix(color, vec3(0.44, 0.31, 0.56), step(uv.y, far));
    float middle = ridge(x + 3.0, 0.31, 0.06, 4.0);
    color = mix(color, vec3(0.33, 0.23, 0.46), step(uv.y, middle));
    float near = ridge(x + 7.0, 0.22, 0.05, 9.0);
    color = mix(color, vec3(0.23, 0.16, 0.34), step(uv.y, near));
    float trees = 0.10 + 0.05 * abs(sin(x * 40.0)) * noise(vec2(x * 8.0, 1.0)) + 0.02 * noise(vec2(x * 60.0, 3.0));
    color = mix(color, vec3(0.11, 0.07, 0.16), step(uv.y, trees));
    return color;
}

void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = fragCoord / iResolution.xy;
    vec4 terminal = texture(iChannel0, uv);
    vec3 background = texture(iChannel0, vec2(0.5) / iResolution.xy).rgb;
    float text = smoothstep(0.015, 0.08, distance(terminal.rgb, background));
    vec3 picture = pow(landscape(uv, iResolution.x / iResolution.y), vec3(2.2));
    fragColor = vec4(mix(picture, terminal.rgb, text), 1.0);
}
