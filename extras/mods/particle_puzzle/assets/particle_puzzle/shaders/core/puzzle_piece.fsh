#version 330

uniform sampler2D PuzzleTex;

in vec2 texCoord0;
in vec4 vertexColor;

out vec4 fragColor;

void main() {
    vec4 tex = texture(PuzzleTex, texCoord0);
    if (tex.a < 0.02) {
        discard;
    }
    vec4 color = tex * vertexColor;
    // Slight emissive boost so night-sky jigsaw pieces glow vividly
    color.rgb = min(color.rgb * 1.18, vec3(1.0));
    fragColor = color;
}
