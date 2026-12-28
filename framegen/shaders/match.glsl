// Comparison of blocks, two neighbouring ones in each group: neighbours read neighbouring pixels,
// which keeps the texture cache useful. 32 invocations work on each block. With `PORTABLE`, for
// cards that cannot add up across that many, each invocation does a whole block, 8x8 in a group.
#ifdef PORTABLE
const uint SHARE = 1;
layout(local_size_x = 8, local_size_y = 8) in;
#else
#extension GL_KHR_shader_subgroup_clustered : require
const uint SHARE = 32;
layout(local_size_x = 64) in;
#endif

const int PARTS = 32;

ivec2 match_block() {
#ifdef PORTABLE
    return ivec2(gl_GlobalInvocationID.xy);
#else
    return ivec2(gl_WorkGroupID.x * 2 + gl_LocalInvocationIndex / SHARE, gl_WorkGroupID.y);
#endif
}

// Whether this invocation is the one that writes the result of its block.
bool match_writes() {
    return gl_LocalInvocationIndex % SHARE == 0;
}

vec4 differences(ivec2 origin, ivec2 vector, vec2 pixel, int part) {
    int y = part / 4 * 2;
    ivec2 offset = ivec2((y & 2) + part % 4 * 4, y);
    ivec2 a = origin - covered_before(vector) - (WINDOW - BLOCK) / 2 + 1 + offset;
    vec4 before = textureGather(luma[level], a * pixel);
    vec4 after = textureGather(luma[LEVELS + level], (a + vector) * pixel);
    return abs(before - after);
}

// Sum of differences over the window. Reads half of it, in groups of 2x2 pixels like a chessboard.
// All the invocations of a block have to call it with the same vector.
float difference(ivec2 origin, ivec2 vector) {
    ivec2 size = textureSize(luma[level], 0);
    if (moves_out(size, origin, vector)) {
        return (at == 0 || at == 256 ? LOST : OUTSIDE) * WINDOW * WINDOW;
    }
    vec2 pixel = 1.0 / vec2(size);
#ifdef PORTABLE
    vec4 sum = vec4(0.0);
    for (int part = 0; part < PARTS; part++) {
        sum += differences(origin, vector, pixel, part);
    }
    return dot(sum, vec4(1.0)) * 255.0 * 2.0;
#else
    vec4 own = differences(origin, vector, pixel, int(gl_LocalInvocationIndex % SHARE));
    return subgroupClusteredAdd(dot(own, vec4(1.0)), SHARE) * 255.0 * 2.0;
#endif
}
