#version 440
// What the game page draws over its art (and trailer), in one pass, dithered:
//
// 1. The spot under the logo, the buttons and the meta line: the art itself, blurred, in a
//    soft ellipse centred on the art's leading bottom corner that reaches past them (the page
//    sets it, Game.qml spotCentre; `blur` of it: 0 leaves the art as it is), with a veil of
//    `veilColor` over it (`veil`). Both amounts come from the app's src/hero_shade.rs: the blur
//    only for art crowded with small sharp details, the veil only as strong as the text on it
//    needs. The edge is long, most of a radius: a short one drew a box on light art.
// 2. The bottom fade: the art ends in exactly the page's colour, a smoothstep from
//    `bottomFrom` to `bottomTo` of the height (past 1 for none: the light theme's art ends in
//    its own rounded edge instead).
//
// The blur samples `spotTex`, the art and trailer under the spot rendered by a mipmapped
// ShaderEffectSource: a few taps of a deep mip level give a wide, soft blur for little work.
// The level is a bias on texture() (drawn about 1:1, the bias is the level), and the texel size
// comes from QML: GLSL ES 100, one of the targets, has neither textureLod nor textureSize.
//
// Clipped to the art's own rounded corners (the same rounded box as kit/shaders/roundclip.frag,
// which clips the art): drawn as a rectangle, the spot's blurred art and its veil showed past
// the page's round top-leading corner, half see-through over the window (the author, on light
// art, 06.12.2026). The straight edges keep their one pixel past the art.
//
// Dithered: from a near-black art to a dark page there are only about 16 colour values, so a
// fade came out in bands some 20 px wide (the author saw them, 25.11.2026). Half a colour value
// of noise (interleaved gradient noise, per device pixel) is added to the premultiplied colour
// before the 8-bit target rounds it: the bands melt into a grain too fine to see.
// Compiled with Qt's qsb by the kit's build.rs.

layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;

layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    // The page's colour, for the bottom fade, and the veil's (alphas not used).
    vec4 fadeColor;
    vec4 veilColor;
    // The area `spotTex` covers, in item units: x, y, width, height.
    vec4 spotRect;
    // The item's size; the spot's core ellipse (centre, radii), in item units.
    vec2 size;
    vec2 spotCenter;
    vec2 spotHalf;
    // Where the spot's soft edge ends, in the core's radii.
    float spotEdge;
    // 0..1: how much of the spot is the blurred art, and how dark its veil is.
    float blur;
    float veil;
    // One texel of `spotTex` (0..1 units), and the mip level the blur samples (deeper: wider).
    vec2 spotTexel;
    float lod;
    // Where the bottom fade starts and where it is full, 0..1 of the item's height.
    float bottomFrom;
    float bottomTo;
    // The art's rectangle in item units (x, y, width, height) and its corner radii: bottom
    // right, top right, bottom left, top left (as roundclip.frag).
    vec4 artRect;
    vec4 artRadii;
};

layout(binding = 1) uniform sampler2D spotTex;

// Jorge Jimenez's interleaved gradient noise: 0..1, even, no texture.
float noise(vec2 pixel)
{
    return fract(52.9829189 * fract(dot(pixel, vec2(0.06711056, 0.00583715))));
}

float roundedBox(vec2 p, vec2 halfSize, vec4 r)
{
    // y grows downwards: p.y > 0 is the bottom half.
    r.xy = (p.x > 0.0) ? r.xy : r.zw;
    r.x = (p.y > 0.0) ? r.x : r.y;
    vec2 q = abs(p) - halfSize + r.x;
    return min(max(q.x, q.y), 0.0) + length(max(q, 0.0)) - r.x;
}

// How much of this fragment is within the art: its rounded corners antialiased over one device
// pixel; along the straight edges one item unit more, as the item is wider than the art.
float artCoverage(vec2 p)
{
    vec2 halfSize = artRect.zw * 0.5;
    vec2 c = p - artRect.xy - halfSize;
    float d = roundedBox(c, halfSize, artRadii);
    vec4 r = artRadii;
    float corner = (c.x > 0.0) ? ((c.y > 0.0) ? r.x : r.y) : ((c.y > 0.0) ? r.z : r.w);
    bool inCorner = abs(c.x) > halfSize.x - corner && abs(c.y) > halfSize.y - corner && corner > 0.0;
    if (!inCorner)
        d -= 1.0;
    float aa = max(fwidth(d), 1e-4);
    return clamp(0.5 - d / aa, 0.0, 1.0);
}

vec3 blurred(vec2 p)
{
    vec2 uv = (p - spotRect.xy) / max(spotRect.zw, vec2(1.0));
    vec2 texel = exp2(lod) * spotTexel;
    vec3 sum = vec3(0.0);
    float total = 0.0;
    for (int j = -2; j <= 2; j++) {
        for (int i = -2; i <= 2; i++) {
            float w = (3.0 - abs(float(i))) * (3.0 - abs(float(j)));
            sum += texture(spotTex, uv + vec2(i, j) * texel, lod).rgb * w;
            total += w;
        }
    }
    return sum / total;
}

void main()
{
    vec2 p = qt_TexCoord0 * size;

    // The spot: full in its core ellipse, thinning to nothing by `spotEdge` of its radii
    // (src/hero_shade.rs spot_mask is the same).
    float r = length((p - spotCenter) / max(spotHalf, vec2(1.0)));
    float m = 1.0 - smoothstep(1.0, max(spotEdge, 1.001), r);

    // Premultiplied, layer over layer: the blurred art, the veil, the bottom fade.
    float a1 = m * blur;
    vec3 rgb = a1 > 0.0 ? blurred(p) * a1 : vec3(0.0);
    float a = a1;
    float a2 = m * veil;
    rgb = veilColor.rgb * a2 + rgb * (1.0 - a2);
    a = a2 + a * (1.0 - a2);
    float a3 = smoothstep(bottomFrom, bottomTo, qt_TexCoord0.y);
    rgb = fadeColor.rgb * a3 + rgb * (1.0 - a3);
    a = a3 + a * (1.0 - a3);

    // Half a colour value either way, faded out where the layers are all but nothing (a
    // negative colour would be cut at zero and darken the art) and where they are all but
    // full (the page's colour stays exact where the art has ended).
    float n = (noise(gl_FragCoord.xy) - 0.5) / 255.0 * clamp(a * 32.0, 0.0, 1.0)
              * clamp((1.0 - a) * 32.0, 0.0, 1.0);
    fragColor = vec4(max(rgb + n, vec3(0.0)), a) * (artCoverage(p) * qt_Opacity);
}
