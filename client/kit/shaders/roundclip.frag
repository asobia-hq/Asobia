#version 440
// Clips a texture (a layered item, such as a playing video) to a rounded rectangle with its
// own corner radii, antialiased analytically. Used by VideoLayer.qml (see VideoSurface.qml).
//
// The coverage comes from the signed distance to the rounded rectangle (the well-known rounded
// box distance, as in Inigo Quilez's 2D distance functions), measured in item units and turned
// into device pixels with fwidth(): the edge is antialiased over one device pixel at any
// scale, device pixel ratio and transform, also while the item scales or its radii change,
// with no geometry and no mask texture.
//
// The effect's quad reaches `pad` item units beyond the clipped rectangle on every side. A
// quad exactly the rectangle's size gets no fragments for pixels whose centres lie just
// outside it, so an edge at a fraction of a pixel (a lit card scaled by 1.02) came out hard,
// up to half a pixel's coverage off (measured with ASOBIA_PROBE=video).
// Compiled with Qt's qsb by the kit's build.rs.

layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;

layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    // The clipped rectangle's size in item units (the quad is `pad` larger on each side).
    vec2 size;
    float pad;
    // Corner radii in item units: bottom right, top right, bottom left, top left.
    vec4 radii;
};

layout(binding = 1) uniform sampler2D source;

float roundedBox(vec2 p, vec2 halfSize, vec4 r)
{
    // y grows downwards: p.y > 0 is the bottom half.
    r.xy = (p.x > 0.0) ? r.xy : r.zw;
    r.x = (p.y > 0.0) ? r.x : r.y;
    vec2 q = abs(p) - halfSize + r.x;
    return min(max(q.x, q.y), 0.0) + length(max(q, 0.0)) - r.x;
}

void main()
{
    // Item units, 0..size inside the rectangle.
    vec2 at = qt_TexCoord0 * (size + 2.0 * pad) - pad;
    float d = roundedBox(at - size * 0.5, size * 0.5, radii);
    float aa = max(fwidth(d), 1e-4);
    float coverage = clamp(0.5 - d / aa, 0.0, 1.0);
    // The texture covers the rectangle; outside it the clamped edge texel only shows through
    // the antialiased fringe.
    fragColor = texture(source, clamp(at / size, 0.0, 1.0)) * (coverage * qt_Opacity);
}
