#include <metal_stdlib>
using namespace metal;

struct TargetUniforms { float2 size; };
struct DrawUniforms { float4 tint; float depth; float mode; float2 param; };

static float4 stellar_clip(float2 px, float depth, constant TargetUniforms& target) {
    float2 ndc = float2(px.x / target.size.x * 2.0 - 1.0, 1.0 - px.y / target.size.y * 2.0);
    return float4(ndc, depth, 1.0);
}

// A directly clipped source skips the intermediate RGBA16Float attachment.
// Keep the same truncation to ten fraction bits, including the uniformly
// spaced subnormals below 2^-14. Inputs are finite, premultiplied colors.
static float4 stellar_layer_sample(float4 value, float mode) {
    if (mode != 2.0) return value;
    float4 normal = as_type<float4>(as_type<uint4>(value) & uint4(0xffffe000u));
    float4 tiny = trunc(value * 16777216.0f) / 16777216.0f;
    return select(normal, tiny, abs(value) < 0x1p-14f);
}

struct SolidVertex { packed_float2 position; packed_float4 color; };
struct SolidOut { float4 position [[position]]; float4 color; };

vertex SolidOut stellar_solid_vertex(uint vid [[vertex_id]],
                                     const device SolidVertex* vertices [[buffer(0)]],
                                     constant DrawUniforms& draw [[buffer(1)]],
                                     constant TargetUniforms& target [[buffer(2)]]) {
    SolidVertex v = vertices[vid];
    SolidOut out;
    out.position = stellar_clip(float2(v.position), draw.depth, target);
    out.color = stellar_layer_sample(float4(v.color) * draw.tint, draw.mode);
    return out;
}

fragment float4 stellar_solid_fragment(SolidOut in [[stage_in]]) {
    return in.color;
}

fragment float4 stellar_clip_stencil_fragment(SolidOut in [[stage_in]]) {
    return float4(0.0);
}

fragment float4 stellar_clip_mask_fragment(SolidOut in [[stage_in]],
                                           constant DrawUniforms& draw [[buffer(1)]]) {
    return float4(draw.tint.a);
}

struct TexturedVertex { packed_float2 position; packed_float2 uv; };
struct TexturedOut { float4 position [[position]]; float2 uv; };

vertex TexturedOut stellar_textured_vertex(uint vid [[vertex_id]],
                                           const device TexturedVertex* vertices [[buffer(0)]],
                                           constant DrawUniforms& draw [[buffer(1)]],
                                           constant TargetUniforms& target [[buffer(2)]]) {
    TexturedVertex v = vertices[vid];
    TexturedOut out;
    out.position = stellar_clip(float2(v.position), draw.depth, target);
    out.uv = float2(v.uv);
    return out;
}

fragment float4 stellar_texture_fragment(TexturedOut in [[stage_in]],
                                         constant DrawUniforms& draw [[buffer(1)]],
                                         texture2d<float> source [[texture(0)]],
                                         sampler source_sampler [[sampler(0)]]) {
    float4 value = source.sample(source_sampler, in.uv) * draw.tint;
    return stellar_layer_sample(value, draw.mode);
}

static uint band_corner(uint vid) {
    uint i = vid % 6u;
    return (i < 3u) ? i : ((i == 3u) ? 0u : i - 2u);
}

struct CoverageBand {
    packed_float4 x;
    packed_float2 y;
    uint mask;
};

vertex SolidOut stellar_coverage_vertex(uint vid [[vertex_id]],
                                        const device CoverageBand* bands [[buffer(0)]],
                                        constant DrawUniforms& draw [[buffer(1)]],
                                        constant TargetUniforms& target [[buffer(2)]]) {
    CoverageBand v = bands[vid / 6u];
    uint corner = band_corner(vid);
    float2 position = float2(float4(v.x)[corner], float2(v.y)[corner >> 1u]);
    float2 pair = float2(uint2(v.mask, v.mask >> 8) & 255u) / 255.0;
    SolidOut out;
    float2 offset = (v.mask & 0x20000u) ? draw.tint.xy : draw.param;
    out.position = stellar_clip(position + offset, draw.depth, target);
    out.color = (v.mask & 0x10000u) ? float4(0.0, 0.0, pair) : float4(pair, 0.0, 0.0);
    return out;
}

// Each primitive is self-contained, so a partial update can splice
// consecutive ranges without rewriting indices. The high byte of each
// header holds a style mark. Other records point back to the header.
struct CanvasBand {
    packed_uint4 a;
    packed_uint4 b;
    uint c;
    uint distance;
};
struct CanvasOut {
    float4 position [[position]];
    float2 uv;
    float4 tint [[flat]];
    float4 clip [[flat]];
    uint mask [[flat]];
    uint material [[flat]];
};

vertex CanvasOut stellar_canvas_vertex(uint vid [[vertex_id]],
                                       const device CanvasBand* bands [[buffer(0)]],
                                       constant DrawUniforms& draw [[buffer(1)]],
                                       constant TargetUniforms& target [[buffer(2)]]) {
    uint index = vid / 6u;
    CanvasBand v = bands[index];
    CanvasOut out = {};
    if (v.distance == 0u || v.distance > index) {
        out.position = float4(2.0, 2.0, 0.0, 1.0);
        return out;
    }
    CanvasBand style = bands[index - v.distance];
    if (draw.mode == 1.0 && (style.distance >> 24u) == 0xffu) {
        out.position = float4(2.0, 2.0, 0.0, 1.0);
        return out;
    }
    out.tint = (draw.mode == 1.0 && (style.distance >> 24u) == 0x81u)
        ? draw.tint : as_type<float4>(uint4(style.a));
    float2 offset = (style.c & 0x20000u) ? draw.tint.xy : draw.param;
    out.clip = as_type<float4>(uint4(style.b)) + offset.xyxy;
    out.mask = style.c & 0x1ffffu;
    out.material = style.c >> 24u;
    uint corner = band_corner(vid);
    uint row = corner >> 1u;
    float2 position;
    if ((out.material & 3u) == 0u) {
        float2 fraction = float2(as_type<float4>(uint4(v.a))[corner], as_type<float2>(uint4(v.b).xy)[row]);
        short4 x = as_type<short4>(uint4(v.b).zw);
        short2 y = as_type<short2>(v.c);
        // A pan is exact on the 1/64 pixel grid. Add fixed-point components
        // first so fast math cannot reassociate the fractional residual.
        int2 whole = int2(x[corner], y[row]) * 64 + int2(offset * 64.0);
        position = float2(whole) * (1.0 / 64.0) + fraction;
    } else {
        uint col = (corner == 1u || corner == 2u) ? 2u : 0u;
        float4 rect = as_type<float4>(uint4(v.a));
        float4 uv = as_type<float4>(uint4(v.b));
        position = float2(rect[col], rect[row * 2u + 1u]) + offset;
        out.uv = float2(uv[col], uv[row * 2u + 1u]);
    }
    out.position = stellar_clip(position, draw.depth, target);
    return out;
}

// Each record is 28 bytes. Header clips are the first included and
// first excluded pixel of a single-sample target, in device coordinates.
struct DeviceBand {
    packed_float4 x;
    packed_uint2 y;
    uint distance;
};

vertex CanvasOut stellar_device_vertex(uint vid [[vertex_id]],
                                       const device DeviceBand* bands [[buffer(0)]],
                                       constant DrawUniforms& draw [[buffer(1)]],
                                       constant TargetUniforms& target [[buffer(2)]]) {
    uint index = vid / 6u;
    DeviceBand v = bands[index];
    CanvasOut out = {};
    if (v.distance == 0u || v.distance > index) {
        out.position = float4(2.0, 2.0, 0.0, 1.0);
        return out;
    }
    DeviceBand style = bands[index - v.distance];
    uint mark = style.distance >> 24u;
    if (draw.mode == 1.0 && mark == 0xffu) {
        out.position = float4(2.0, 2.0, 0.0, 1.0);
        return out;
    }
    out.mask = style.distance & 0x1ffffu;
    out.material = (style.distance >> 18u) & 7u;
    out.clip = float4(as_type<ushort4>(uint2(style.y)));
    uint corner = band_corner(vid);
    uint row = corner >> 1u;
    float2 y = as_type<float2>(uint2(v.y));
    float2 position;
    if ((out.material & 3u) == 0u) {
        position = float2(float4(v.x)[corner], y[row]);
        out.tint = (draw.mode == 1.0 && mark == 0x81u) ? draw.tint : float4(style.x);
    } else {
        uint col = (corner == 1u || corner == 2u) ? 2u : 0u;
        float4 uv = float4(y, float4(style.x).zw);
        position = float2(float4(v.x)[col], float4(v.x)[row * 2u + 1u]);
        out.uv = float2(uv[col], uv[row * 2u + 1u]);
        out.tint = float4(style.x.x);
    }
    out.position = stellar_clip(position, draw.depth, target);
    return out;
}

fragment float4 stellar_canvas_fragment(CanvasOut in [[stage_in]],
                                        texture2d<float> image [[texture(0)]],
                                        texture2d<float, access::read> masks [[texture(1)]],
                                        sampler nearest_filter [[sampler(0)]],
                                        sampler linear_filter [[sampler(1)]]) {
    if (any(in.position.xy < in.clip.xy) || any(in.position.xy >= in.clip.zw))
        discard_fragment();
    if (in.mask != 0) {
        uint2 pixel = uint2(in.position.xy);
        if (pixel.x >= masks.get_width() || pixel.y >= masks.get_height()) discard_fragment();
        float4 channels = masks.read(pixel);
        float2 pair = (in.mask & 0x10000u) ? channels.ba : channels.rg;
        uint2 bytes = uint2(pair * 255.0 + 0.5);
        if ((bytes.x | (bytes.y << 8)) != (in.mask & 0xffffu)) discard_fragment();
    }
    float4 value = in.tint;
    uint kind = in.material & 3u;
    if (kind == 1u) value *= image.sample(nearest_filter, in.uv);
    if (kind == 2u) value *= image.sample(linear_filter, in.uv);
    return stellar_layer_sample(value, (in.material & 4u) ? 2.0 : 0.0);
}

static float4 stellar_layer_source(TexturedOut in, constant DrawUniforms& draw,
                                   texture2d<float> source, sampler source_sampler,
                                   texture2d<float> mask, sampler mask_sampler) {
    float4 value = source.sample(source_sampler, in.uv) * draw.tint;
    if (draw.mode > 0.5) {
        value *= mask.sample(mask_sampler, in.uv).r;
    }
    return value;
}

fragment float4 stellar_layer_fragment(TexturedOut in [[stage_in]],
                                       constant DrawUniforms& draw [[buffer(1)]],
                                       texture2d<float> source [[texture(0)]],
                                       sampler source_sampler [[sampler(0)]],
                                       texture2d<float> mask [[texture(1)]],
                                       sampler mask_sampler [[sampler(1)]]) {
    return stellar_layer_source(in, draw, source, source_sampler, mask, mask_sampler);
}

// W3C separable blend 함수 B(cb, cs). mode: 0 normal, 1 multiply, 2 screen, 3 overlay, 4 darken, 5 lighten
// (SceneBlendMode tag).
static float stellar_blend_channel(uint mode, float cb, float cs) {
    switch (mode) {
        case 1: return cb * cs;
        case 2: return cb + cs - cb * cs;
        case 3: return cb <= 0.5 ? 2.0 * cb * cs : cs + (2.0 * cb - 1.0) - cs * (2.0 * cb - 1.0);
        case 4: return min(cb, cs);
        case 5: return max(cb, cs);
        default: return cs;
    }
}

static float4 stellar_composite(uint mode, float4 src, float4 dst) {
    float as = src.a;
    float ab = dst.a;
    float3 cs = as > 0.0 ? src.rgb / as : float3(0.0);
    float3 cb = ab > 0.0 ? dst.rgb / ab : float3(0.0);
    float3 b = float3(stellar_blend_channel(mode, cb.r, cs.r),
                      stellar_blend_channel(mode, cb.g, cs.g),
                      stellar_blend_channel(mode, cb.b, cs.b));
    float3 co = src.rgb * (1.0 - ab) + dst.rgb * (1.0 - as) + as * ab * b;
    return float4(co, as + ab * (1.0 - as));
}

#define STELLAR_BLEND_FRAGMENT(NAME, MODE)                                                      \
fragment float4 NAME(TexturedOut in [[stage_in]],                                               \
                     float4 backdrop [[color(0)]],                                              \
                     constant DrawUniforms& draw [[buffer(1)]],                                 \
                     texture2d<float> source [[texture(0)]],                                    \
                     sampler source_sampler [[sampler(0)]],                                     \
                     texture2d<float> mask [[texture(1)]],                                      \
                     sampler mask_sampler [[sampler(1)]]) {                                     \
    float4 src = stellar_layer_source(in, draw, source, source_sampler, mask, mask_sampler);   \
    return stellar_composite(MODE, src, backdrop);                                              \
}

STELLAR_BLEND_FRAGMENT(stellar_blend_normal_fragment, 0)
STELLAR_BLEND_FRAGMENT(stellar_blend_multiply_fragment, 1)
STELLAR_BLEND_FRAGMENT(stellar_blend_screen_fragment, 2)
STELLAR_BLEND_FRAGMENT(stellar_blend_overlay_fragment, 3)
STELLAR_BLEND_FRAGMENT(stellar_blend_darken_fragment, 4)
STELLAR_BLEND_FRAGMENT(stellar_blend_lighten_fragment, 5)

struct BlurUniforms { float4 tint; float depth; float sigma; float2 direction; float source_alpha; float pad0; float pad1; float pad2; };

fragment float4 stellar_blur_fragment(TexturedOut in [[stage_in]],
                                      constant BlurUniforms& blur [[buffer(1)]],
                                      texture2d<float> source [[texture(0)]]) {
    int2 size = int2(source.get_width(), source.get_height());
    int2 p = int2(floor(in.position.xy));
    int radius = blur.sigma > 0.0 ? int(ceil(3.0 * blur.sigma)) : 0;
    int2 dir = int2(blur.direction);
    float4 sum = float4(0.0);
    float total = 0.0;
    for (int i = -radius; i <= radius; ++i) {
        float w = radius == 0 ? 1.0 : exp(-float(i * i) / (2.0 * blur.sigma * blur.sigma));
        int2 q = p + dir * i;
        float4 v = float4(0.0);
        if (q.x >= 0 && q.y >= 0 && q.x < size.x && q.y < size.y) {
            v = source.read(uint2(q));
        }
        if (blur.source_alpha > 0.5) {
            v = float4(v.a);
        }
        sum += w * v;
        total += w;
    }
    return sum / total * blur.tint;
}

fragment float4 stellar_glyph_fragment(TexturedOut in [[stage_in]],
                                       constant DrawUniforms& draw [[buffer(1)]],
                                       texture2d<float> source [[texture(0)]],
                                       sampler source_sampler [[sampler(0)]]) {
    return draw.tint * source.sample(source_sampler, in.uv).r;
}
