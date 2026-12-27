#version 100

//_DEFINES_

precision mediump float;
uniform sampler2D tex;
uniform float alpha;
varying vec2 v_coords;

#if defined(DEBUG_FLAGS)
uniform float tint;
#endif

uniform vec2 u_step;
// Half a texel. These textures repeat, which would bring in the opposite edge.
uniform vec2 u_half;

void main() {
    vec3 sum = vec3(0.0);
    float total = 0.0;
    for (int i = -3; i <= 3; i++) {
        float offset = float(i);
        float weight = exp(-offset * offset / 8.0);
        sum += texture2D(tex, clamp(v_coords + offset * u_step, u_half, 1.0 - u_half)).rgb * weight;
        total += weight;
    }
    gl_FragColor = vec4(sum / total, 1.0) * alpha;
}
