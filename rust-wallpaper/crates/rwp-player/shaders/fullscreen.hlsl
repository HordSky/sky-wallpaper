// Tam giác phủ toàn màn hình + lấy mẫu texture BC1. Biên dịch trước (build.rs)
// sang DXBC SM4.0 để rwp-player không phải nạp d3dcompiler_47.dll khi chạy.
//
//   vs_main : vs_4_0  (không cần vertex buffer, dùng SV_VertexID)
//   ps_main : ps_4_0

cbuffer Params : register(b0)
{
    // xy = hệ số nhân UV, zw = độ lệch UV (chế độ "cover" khi tỷ lệ màn hình khác 16:9)
    float4 uv_scale_offset;
};

Texture2D    tex  : register(t0);
SamplerState samp : register(s0);

struct VSOut
{
    float4 pos : SV_Position;
    float2 uv  : TEXCOORD0;
};

VSOut vs_main(uint id : SV_VertexID)
{
    VSOut o;
    float2 p = float2((id << 1) & 2, id & 2);          // (0,0) (2,0) (0,2)
    o.pos = float4(p * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
    o.uv  = p;
    return o;
}

float4 ps_main(VSOut i) : SV_Target
{
    float2 uv = i.uv * uv_scale_offset.xy + uv_scale_offset.zw;
    return float4(tex.Sample(samp, uv).rgb, 1.0);
}
