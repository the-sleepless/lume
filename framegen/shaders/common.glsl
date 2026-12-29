// Same algorithm and constants as motion.rs and warp.rs, the CPU version.
const int BLOCK = 8;
const int LEVELS = 5;
const int PROJECTED = 1;
const int WINDOW = 16;
const int SMOOTHNESS = 24;
const float OUTSIDE = 12.0;
const float LOST = 40.0;
const float RELIABLE = 10.0;

// Difference from what is beside it that makes something drawn.
const float DRAWN = 0.12;

const uint BACKGROUND = 1;
const uint COVERED = 2;

// Fields of whole vectors: those found from each real frame and the one of the generated frame.
const int GENERATED = 2;

// The lighter search tries fewer motions.
layout(constant_id = 0) const bool LIGHT = false;

layout(push_constant) uniform Push {
    // Position of the generated frame, in 1/256.
    int at;
    int level;
    // Frame, or field of vectors. In the last step, how many searches there were before.
    int frame;
    // Whether the vectors of the two real frames before these are still in `steps`.
    int past;
};

layout(set = 0, binding = 0) uniform sampler2D frames[2];
// Reduced copies: the levels of the previous frame, then those of the next one.
layout(set = 0, binding = 1) uniform sampler2D luma[2 * LEVELS];
layout(set = 0, binding = 2) uniform writeonly image2D luma_out[2 * LEVELS];
layout(set = 0, binding = 3) uniform writeonly image2D result;
// 1 where the pixel moves. Outside the frame it reads 0.
layout(set = 0, binding = 4) uniform sampler2D moving;
layout(set = 0, binding = 5) uniform writeonly image2D moving_out;

struct Block {
    uint still;
    uint background;
    uint marks;
};
layout(set = 0, binding = 6, std430) buffer Blocks { Block blocks[]; };
// Whole vectors of every field, one level after the other.
layout(set = 0, binding = 7, std430) buffer Steps { ivec2 steps[]; };
// Vector, difference and whether it is unknown. On the reduced levels, the vectors of a field before
// they are filtered, one field after the other.
layout(set = 0, binding = 8, std430) buffer Measured { vec4 measured[]; };
// Vector and difference. Before the projection, the filled vectors of each real frame.
layout(set = 0, binding = 9, std430) buffer Field { vec4 field[]; };

struct Meeting {
    vec2 front;
    vec2 back;
    // 0: none, 1: the motions come together, 2: they move apart.
    uint kind;
};
layout(set = 0, binding = 10, std430) buffer Meetings { Meeting meetings[]; };

// For each block of the projected level, the best cost of what lands there and which block it is, or `NOTHING`.
layout(set = 0, binding = 11, std430) buffer Landed {
    // What each frame is multiplied by to be compared, when the picture fades.
    vec2 light;
    // Whether they show different places, from 0 to 1.
    float cut;
    uint landed[];
};
const uint NOTHING = 0xffffffff;
const int SOURCE_BITS = 18;

struct Doubt {
    float single;
    float faded;
    // How much a mistake would show, from 0 to 1.
    float weight;
};
layout(set = 0, binding = 12, std430) buffer Doubts { Doubt doubts[]; };
// The frames as they came. `frames` are the copies that are compared, larger or smaller according
// to the scale, and every size and vector is in their pixels.
layout(set = 0, binding = 13) uniform sampler2D full[2];
layout(set = 0, binding = 14) uniform writeonly image2D frames_out[2];
// The average of what the searches before this one made.
layout(set = 0, binding = 15) uniform sampler2D earlier;

// How much the colours of the frames differ, each as bright as the other. A light that is brighter than
// white stays white for a while when it fades, so neither goes over it.
vec3 unlike_light(vec3 before, vec3 after) {
    return abs(min(before * light.x, vec3(1.0)) - min(after * light.y, vec3(1.0)));
}

// Where it is darker, everything looks the same in a fade.
bool is_seen(vec3 color) {
    return max(max(color.r, color.g), color.b) > 12.0 / 255.0;
}

bool is_same(vec3 before, vec3 after) {
    return all(lessThan(abs(before - after), vec3(1.5 / 255.0)));
}

// Whether a pixel keeps its brightness while the rest of the picture fades: only the interface does.
bool is_kept(vec3 before, vec3 after) {
    return light != vec2(1.0) && is_seen(after) && is_same(before, after);
}

// Whether something is drawn at a place, given from 0 to 1 on each side of the frame.
bool is_drawn(vec2 place) {
    vec2 pixel = 2.0 / vec2(textureSize(full[1], 0));
    vec3 middle = textureLod(full[1], place, 0.0).rgb;
    vec3 most = vec3(0.0);
    for (int i = 0; i < 4; i++) {
        vec2 side = i < 2 ? vec2(i * 2 - 1, 0) : vec2(0, i * 2 - 5);
        most = max(most, abs(textureLod(full[1], place + side * pixel, 0.0).rgb - middle));
    }
    return max(max(most.r, most.g), most.b) * light.y > DRAWN;
}

// Whether a pixel is the same in both frames, also when it fades with the rest of the picture. Then it
// has to be drawn, as letters are: a clear sky that moves looks the same too.
bool is_still(vec3 before, vec3 after, vec2 place) {
    if (is_same(before, after)) {
        return true;
    }
    vec3 a = before / light.y;
    vec3 b = after / light.x;
    return light != vec2(1.0) && is_seen(b) && all(lessThan(abs(a - b), vec3(2.5 / 255.0))) && is_drawn(place);
}

ivec2 level_size(int level) {
    return textureSize(luma[0], 0) + (1 << level) - 1 >> level;
}

ivec2 level_grid(int level) {
    return (level_size(level) + BLOCK - 1) / BLOCK;
}

int level_start(int level) {
    int start = 0;
    for (int i = 0; i < level; i++) {
        ivec2 grid = level_grid(i);
        start += grid.x * grid.y;
    }
    return start;
}

int cells(int level) {
    ivec2 grid = level_grid(level);
    return grid.x * grid.y;
}

// Where the vectors of a field start in `steps`.
int field_start(int field, int level) {
    return field * level_start(LEVELS) + level_start(level);
}

int index_in(ivec2 grid, ivec2 block) {
    return block.y * grid.x + block.x;
}

// Position of a value in a range given by its start and length, from 0 to 1.
float ramp(float value, vec2 range) {
    return clamp((value - range.x) / range.y, 0.0, 1.0);
}

bool inside(ivec2 position, ivec2 size) {
    return all(greaterThanEqual(position, ivec2(0))) && all(lessThan(position, size));
}

ivec2 covered_before(ivec2 vector) {
    return vector * at + 128 >> 8;
}

bool moves_out(ivec2 size, ivec2 origin, ivec2 vector) {
    ivec2 centre = origin - covered_before(vector) + BLOCK / 2;
    return !inside(centre, size) || !inside(centre + vector, size);
}
