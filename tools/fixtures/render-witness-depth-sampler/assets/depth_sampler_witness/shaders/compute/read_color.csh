#version 450
layout(local_size_x = 1) in;
layout(std430) buffer Pixels { uint rgba[]; };
uniform sampler2D RasterColor;
void main() {
    // Sample exact texel centres: (2, 2) and (6, 2) in the 8 by 4 linear RGBA8 target.
    rgba[0] = packUnorm4x8(textureLod(RasterColor, vec2(0.3125, 0.625), 0.0));
    rgba[1] = packUnorm4x8(textureLod(RasterColor, vec2(0.8125, 0.625), 0.0));
}
