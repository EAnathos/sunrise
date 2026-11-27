#version 330
uniform sampler2D Quarter;
uniform sampler2D ThreeQuarters;
out vec4 fragColor;
void main() {
    float quarter = texture(Quarter, vec2(0.5)).r;
    float threeQuarters = texture(ThreeQuarters, vec2(0.5)).r;
    fragColor = vec4(gl_FragCoord.x < 4.0 ? quarter : threeQuarters, 0.0, 0.0, 1.0);
}
