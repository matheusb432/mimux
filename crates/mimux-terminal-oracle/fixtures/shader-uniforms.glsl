// Invented oracle fixture: checks the uniforms whose values both terminals know exactly.
// The bottom third of the surface holds one stripe per check, green when it holds and red
// when it does not, above a band that encodes the surface size. The rest shows the terminal.

#define CHECKS 10

vec3 verdict(bool holds) {
    return holds ? vec3(0.1, 0.8, 0.2) : vec3(0.9, 0.1, 0.1);
}

bool check(int index) {
    if (index == 0) {
        return iResolution.xy == iChannelResolution[0].xy && iResolution.z == 1.0
            && iChannelResolution[0].z == 1.0;
    }
    if (index == 1) return iFrameRate == 60.0;
    if (index == 2) return iMouse == vec4(0.0) && iDate == vec4(0.0) && iSampleRate == 0.0;
    if (index == 3) {
        return iChannelTime[0] == 0.0 && iChannelTime[3] == 0.0
            && iChannelResolution[1] == vec3(0.0) && iChannelResolution[3] == vec3(0.0);
    }
    if (index == 4) return iTime >= 0.0 && iTimeDelta >= 0.0 && iFrame >= 1;
    if (index == 5) return iFocus == 1 && iTimeFocus >= 0.0 && iTimeFocus <= iTime;
    if (index == 6) return iCursorVisible == 1;
    if (index == 7) {
        return iCurrentCursorStyle == CURSORSTYLE_BLOCK
            && iPreviousCursorStyle == CURSORSTYLE_BLOCK;
    }
    if (index == 8) return iTimeCursorChange >= 0.0 && iTimeCursorChange <= iTime;
    return iCurrentCursor.z > 0.0 && iCurrentCursor.w > 0.0;
}

void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = fragCoord / iResolution.xy;
    if (uv.y > 1.0 / 3.0) {
        fragColor = texture(iChannel0, uv);
        return;
    }
    int index = int(uv.x * float(CHECKS));
    if (uv.y < 1.0 / 9.0) {
        fragColor = vec4(fract(iResolution.x / 97.0), fract(iResolution.y / 89.0),
                         float(index) / float(CHECKS), 1.0);
        return;
    }
    fragColor = vec4(verdict(check(index)), 1.0);
}
