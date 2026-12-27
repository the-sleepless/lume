#version 100

//_DEFINES_

#ifdef GL_FRAGMENT_PRECISION_HIGH
precision highp float;
#else
precision mediump float;
#endif
uniform sampler2D tex;
uniform float alpha;
varying vec2 v_coords;

#if defined(DEBUG_FLAGS)
uniform float tint;
#endif

// Sizes are in pixels.
uniform vec4 u_src;
uniform vec2 u_half;
uniform vec2 u_size;
uniform float u_radius;
uniform float u_line;
uniform vec3 u_top;
uniform vec3 u_bottom;
uniform float u_solid;
uniform vec4 u_edge;
uniform vec4 u_sheen;

const float VIVID = 1.25;

float outside(vec2 position) {
    vec2 corner = abs(position - u_size * 0.5) - u_size * 0.5 + u_radius;
    return length(max(corner, 0.0)) + min(max(corner.x, corner.y), 0.0) - u_radius;
}

void main() {
    vec2 ratio = (v_coords - u_src.xy) / u_src.zw;
    vec2 position = ratio * u_size;
    vec3 behind = texture2D(tex, clamp(v_coords, u_half, 1.0 - u_half)).rgb;
    float gray = dot(behind, vec3(0.2126, 0.7152, 0.0722));
    behind = clamp(mix(vec3(gray), behind, VIVID), 0.0, 1.0);
    vec3 color = mix(behind, mix(u_top, u_bottom, ratio.y), u_solid);

    float distance = outside(position);
    float coverage = clamp(0.5 - distance, 0.0, 1.0);
    // The light falls on the upper rim only.
    float rim = clamp(outside(position - vec2(0.0, u_line)) + 0.5, 0.0, 1.0);
    float border = clamp(distance + u_line + 0.5, 0.0, 1.0);
    color = mix(color, u_edge.rgb, border * u_edge.a);
    color = mix(color, u_sheen.rgb, rim * u_sheen.a);

    gl_FragColor = vec4(color, 1.0) * coverage * alpha;
}
