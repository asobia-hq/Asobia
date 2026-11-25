#version 440
// The two fades of the game page's art into the page, in one pass, dithered.
//
// Left: the art turns towards the page's colour where the page's own text stands, as strong
// as that art needs (`strength`, worked out by the app's src/hero_shade.rs); its stops come from
// QML (`leftPos`, `leftAlpha`, linear between them), and its top-left corner is the page's
// rounded one. Bottom: the art ends in exactly the page's colour, a smoothstep from
// `bottomFrom` to `bottomTo` of the height (hero_shade.rs uses the same curve). Together:
// 1 - (1 - left)(1 - bottom), the same as two layers of one colour over each other.
//
// Dithered: from a near-black art to a dark page there are only about 16 colour values, so the
// fade came out in bands some 20 px wide, and where the two fades cross, in squares (the
// author saw them, 25.11.2026). Half a colour value of noise (interleaved gradient noise, per
// device pixel) is added to the colour before the 8-bit target rounds it: the bands melt
// into a grain too fine to see. It is added to the premultiplied colour, not to the alpha, so
// it moves the result by the same half value over any art.
// Compiled with Qt's qsb by the kit's build.rs.

layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;

layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    // The page's colour (the alpha is not used).
    vec4 fadeColor;
    // The left fade's four stops: positions (0..1 of `leftWidth`) and alphas.
    vec4 leftPos;
    vec4 leftAlpha;
    // The item's size, the left fade's width and the art's top-left corner, in item units. The
    // art starts `inset` units into the item (the item reaches past it on each side).
    vec2 size;
    float leftWidth;
    float radius;
    float inset;
    // 0..1: how much of the left fade this art needs.
    float strength;
    // Where the bottom fade starts and where it is full, 0..1 of the item's height.
    float bottomFrom;
    float bottomTo;
};

float leftProfile(float u)
{
    if (u < 0.0 || u > 1.0)
        return 0.0;
    if (u <= leftPos.x)
        return leftAlpha.x;
    if (u <= leftPos.y)
        return mix(leftAlpha.x, leftAlpha.y, (u - leftPos.x) / max(leftPos.y - leftPos.x, 1e-6));
    if (u <= leftPos.z)
        return mix(leftAlpha.y, leftAlpha.z, (u - leftPos.y) / max(leftPos.z - leftPos.y, 1e-6));
    if (u <= leftPos.w)
        return mix(leftAlpha.z, leftAlpha.w, (u - leftPos.z) / max(leftPos.w - leftPos.z, 1e-6));
    return leftAlpha.w;
}

// Jorge Jimenez's interleaved gradient noise: 0..1, even, no texture.
float noise(vec2 pixel)
{
    return fract(52.9829189 * fract(dot(pixel, vec2(0.06711056, 0.00583715))));
}

void main()
{
    vec2 p = qt_TexCoord0 * size;
    float x = p.x - inset; // from the art's left edge

    // The page's rounded top-left corner: nothing of the left fade outside it.
    float corner = 1.0;
    if (x < radius && p.y < radius) {
        float d = length(vec2(radius - x, radius - p.y)) - radius;
        corner = clamp(0.5 - d / max(fwidth(d), 1e-4), 0.0, 1.0);
    }
    float left = x < 0.0 ? 0.0 : strength * leftProfile(x / leftWidth) * corner;
    float bottom = smoothstep(bottomFrom, bottomTo, qt_TexCoord0.y);
    float a = 1.0 - (1.0 - left) * (1.0 - bottom);

    // Half a colour value either way, faded out where the fade is all but nothing (a negative
    // colour would be cut at zero and darken the art) and where it is all but full (the page's
    // colour stays exact where the art has ended).
    float n = (noise(gl_FragCoord.xy) - 0.5) / 255.0 * clamp(a * 32.0, 0.0, 1.0)
              * clamp((1.0 - a) * 32.0, 0.0, 1.0);
    vec3 colour = max(fadeColor.rgb * a + n, vec3(0.0));
    fragColor = vec4(colour, a) * qt_Opacity;
}
