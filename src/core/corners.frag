#version 100

//_DEFINES_

#if defined(EXTERNAL)
#extension GL_OES_EGL_image_external : require
#endif

#ifdef GL_FRAGMENT_PRECISION_HIGH
precision highp float;
#else
precision mediump float;
#endif
#if defined(EXTERNAL)
uniform samplerExternalOES tex;
#else
uniform sampler2D tex;
#endif
uniform float alpha;
varying vec2 v_coords;

#if defined(DEBUG_FLAGS)
uniform float tint;
#endif

// The part of the texture drawn, then where it lands inside the window, in pixels.
uniform vec4 u_src;
uniform vec4 u_dst;
uniform vec2 u_frame;
uniform float u_radius;
uniform float u_flipped;
// Texture covered by one pixel on screen, or zero when nothing shrinks.
uniform vec2 u_step;

void main() {
    vec4 color = vec4(0.0);
    if (u_step.x > 0.0) {
        // A shrunk window is averaged over what each pixel covers, or its text
        // turns jagged.
        for (int row = 0; row < 4; row++) {
            for (int column = 0; column < 4; column++) {
                vec2 offset = (vec2(float(column), float(row)) - 1.5) / 4.0;
                color += texture2D(tex, v_coords + offset * u_step);
            }
        }
        color /= 16.0;
    } else {
        color = texture2D(tex, v_coords);
    }
#if defined(NO_ALPHA)
    color = vec4(color.rgb, 1.0);
#endif

    vec2 ratio = (v_coords - u_src.xy) / u_src.zw;
    ratio.y = mix(ratio.y, 1.0 - ratio.y, u_flipped);
    vec2 position = u_dst.xy + ratio * u_dst.zw;
    vec2 corner = abs(position - u_frame * 0.5) - u_frame * 0.5 + u_radius;
    float distance = length(max(corner, 0.0)) + min(max(corner.x, corner.y), 0.0) - u_radius;
    color *= clamp(0.5 - distance, 0.0, 1.0) * alpha;

#if defined(DEBUG_FLAGS)
    if (tint == 1.0)
        color = vec4(0.0, 0.2, 0.0, 0.2) + color * 0.8;
#endif

    gl_FragColor = color;
}
