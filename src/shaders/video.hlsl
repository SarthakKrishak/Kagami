// Draws one decoded NV12 video frame into the phone's screen area with rounded corners.
// Rebuild the .cso files with scripts\build-shaders.ps1 after editing.

cbuffer Params : register(b0)
{
    float2 out_size;  // screen area, pixels
    float2 uv_max;    // part of the texture that holds picture (codecs pad to multiples of 16)
    float2 half_texel;
    float2 tap;       // sample spacing used when shrinking, texture coordinates
    float4 to_r;      // YUV -> RGB rows: (y, u, v, offset)
    float4 to_g;
    float4 to_b;
    float radius;     // corner radius, pixels
    float3 pad;
};

Texture2D<float> luma : register(t0);
Texture2D<float2> chroma : register(t1);
SamplerState linear_clamp : register(s0);

struct Vertex
{
    float4 pos : SV_Position;
    float2 uv : TEXCOORD0;
};

Vertex vs_main(uint id : SV_VertexID)
{
    Vertex v;
    v.uv = float2((id << 1) & 2, id & 2);
    v.pos = float4(v.uv * float2(2, -2) + float2(-1, 1), 0, 1);
    return v;
}

float2 inside(float2 uv)
{
    return clamp(uv, half_texel, uv_max - half_texel);
}

float4 ps_main(Vertex v) : SV_Target
{
    float2 uv = v.uv * uv_max;

    // Four taps on a rotated grid keep small text readable when the picture is shrunk.
    // At 1:1 the spacing is zero and this is a plain copy.
    float y = 0.25 * (luma.Sample(linear_clamp, inside(uv + tap * float2(-0.35, -0.85))) +
                      luma.Sample(linear_clamp, inside(uv + tap * float2(0.85, -0.35))) +
                      luma.Sample(linear_clamp, inside(uv + tap * float2(0.35, 0.85))) +
                      luma.Sample(linear_clamp, inside(uv + tap * float2(-0.85, 0.35))));
    float2 c = chroma.Sample(linear_clamp, clamp(uv, half_texel * 2, uv_max - half_texel * 2));

    float4 yuv = float4(y, c, 1);
    float3 rgb = saturate(float3(dot(yuv, to_r), dot(yuv, to_g), dot(yuv, to_b)));

    // Rounded corners: distance to a rounded box, one pixel of smoothing.
    float2 q = abs(v.pos.xy - out_size * 0.5) - (out_size * 0.5 - radius);
    float d = length(max(q, 0)) + min(max(q.x, q.y), 0) - radius;
    float a = saturate(0.5 - d);
    return float4(rgb * a, a);
}
