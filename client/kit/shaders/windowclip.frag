#version 440
// Shows the part of a layered item (the texture covers the whole item) that lies inside a
// rounded rectangle, the "window", antialiased analytically. Used by ClipWindow.qml: a page
// laid out at full size, seen through a window that grows from a card into the pane.
//
// The same distance-field edge as roundclip.frag (one device pixel soft at any scale and while
// the window moves), but the window is a part of the texture, not all of it, so the texture
// keeps its size while the window changes every frame.
//
// The effect's quad is the window grown by `pad` item units on every side (see roundclip.frag
// for why). Compiled with Qt's qsb by the kit's build.rs.

layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;

layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    // The layered item's size in item units: the texture covers it.
    vec2 full;
    // The window in the item's units: x, y, width, height.
    vec4 box;
    float pad;
    // The window's corner radius, the same at every corner.
    float radius;
};

layout(binding = 1) uniform sampler2D source;

float roundedBox(vec2 p, vec2 halfSize, float r)
{
    vec2 q = abs(p) - halfSize + r;
    return min(max(q.x, q.y), 0.0) + length(max(q, 0.0)) - r;
}

void main()
{
    // Units from the window's top left corner, 0..box.zw inside it.
    vec2 at = qt_TexCoord0 * (box.zw + 2.0 * pad) - pad;
    vec2 hs = box.zw * 0.5;
    float r = min(radius, min(hs.x, hs.y));
    float d = roundedBox(at - hs, hs, r);
    float aa = max(fwidth(d), 1e-4);
    float coverage = clamp(0.5 - d / aa, 0.0, 1.0);
    vec2 uv = clamp((box.xy + at) / max(full, vec2(1.0)), 0.0, 1.0);
    fragColor = texture(source, uv) * (coverage * qt_Opacity);
}
