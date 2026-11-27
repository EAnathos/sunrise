#version 450

// Reads texel (0, 0) of the bound render target and stores its four 8-bit channels, red in the
// lowest byte, in one word of `Out`. The mod reads the word back and compares exact bytes.
layout(local_size_x = 1) in;

uniform sampler2D Probe;

layout(std430) buffer Out {
    uint values[];
};

void main() {
    vec4 c = texelFetch(Probe, ivec2(0, 0), 0);
    uvec4 b = uvec4(round(c * 255.0));
    values[0] = b.r | (b.g << 8) | (b.b << 16) | (b.a << 24);
}
